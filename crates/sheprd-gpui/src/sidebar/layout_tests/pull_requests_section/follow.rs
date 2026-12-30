//! The section follows the window: a chat's update, the tick's order, and
//! what the cached sidebar is told.

use super::*;
use crate::{sidebar::layout_tests::TextProbes, window::host_regions::Region};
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
    assert_eq!(rows(cx), 0, "host A's chat is not the pane in use here");
    focus_pane(&view, "w0", Some("p11"), cx);
    assert_eq!(rows(cx), 1, "this host's chat");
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
    focus_pane(&view, "w0", Some("p10"), cx);
    assert_eq!(numbers(&view, cx), (vec![102], 1), "nor a resting one");
}

#[gpui::test]
fn a_25th_pull_request_adds_the_more_line_without_a_forced_redraw(cx: &mut TestAppContext) {
    let (view, cx, mut guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        (1..=24).collect(),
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
    // With 24 the section lists them all and has no "more" line.
    follow_step(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(rows(cx), 24);
    assert!(cx.debug_bounds("pull-request-more").is_none());
    // The 25th leads, and the oldest goes behind the "more" line.
    read_open(&view, 25, cx);
    guards[0].add_pull_request(pull(25));
    for _ in 0..400 {
        follow_step(cx);
        // A plain frame: the cached sidebar is rebuilt only if it was told.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        if cx.update(|_, cx| listed(view.read(cx), cx).1) == 25 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        cx.debug_bounds("pull-request-more").is_some(),
        "the drawn section does not say 1 more"
    );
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
        vec![101],
        Vec::new(),
    );
    settle_for_tick(&view, &[("p10", "w0"), ("p11", "w0"), ("p20", "w1")], cx);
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
    assert_eq!(rows(cx), 1, "the tick kept the chat");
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
    view.read_with(cx, listed);
    assert!(rebuilds(cx) > settled);
}

#[gpui::test]
fn the_page_is_looked_through_only_when_something_changed(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let first = vec![101];
    let (view, cx, _guards) = open(cx, style, (800., 900.), first, Vec::new());
    let paging = |state: &str| vec![listed_item(101, "Paging", state)];
    seed_listed(&view, paging("open"), HashMap::new(), cx);
    let page = view.read_with(cx, |view, _| view.section_view().unwrap());
    let scans = |cx: &mut VisualTestContext| page.read_with(cx, |page, _| page.scans.get());
    // The step of some ticks, then a frame that redraws the sidebar. (A whole
    // tick would let the page's own worker replace what is listed here.)
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..5 {
            follow(cx);
        }
        let before = sidebar.read_with(cx, |sidebar, _| sidebar.renders);
        sidebar.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(sidebar.read_with(cx, |sidebar, _| sidebar.renders) > before);
    };
    settle(cx);
    let (settled, title) = (scans(cx), |cx: &mut VisualTestContext| {
        cx.update(|_, cx| listed(view.read(cx), cx).0[0].title.clone())
    });
    assert!(settled > 0);
    assert_eq!(title(cx).as_deref(), Some("Paging"));
    settle(cx);
    assert_eq!(scans(cx), settled, "nothing changed");

    // The page lists it anew: one look, then none.
    page.update(cx, |page, cx| {
        page.seed_test_snapshot(paging("merged"), Vec::new(), Vec::new(), cx);
    });
    settle(cx);
    assert_eq!(scans(cx), settled + 1);
    let lifecycle = cx.update(|_, cx| listed(view.read(cx), cx).0[0].lifecycle);
    assert_eq!(lifecycle, Some(crate::pull_request::row::Lifecycle::Merged));

    // A chat that names none: no look at all, whatever the page lists.
    focus_pane(&view, "w0", Some("p11"), cx);
    settle(cx);
    assert_eq!(rows(cx), 0);
    let none = scans(cx);
    page.update(cx, |page, cx| {
        page.seed_test_snapshot(paging("open"), Vec::new(), Vec::new(), cx);
    });
    settle(cx);
    assert_eq!((none, scans(cx)), (settled + 1, settled + 1));
}

#[gpui::test]
fn a_checkout_that_goes_leaves_the_other_ones_answer_in_the_row(cx: &mut TestAppContext) {
    use crate::pull_request::{Input, Origin};
    use std::time::{Duration, Instant};
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let listing = vec![(target("p10"), vec![pull(101)])];
    let (view, cx, _guards) = open_unread(cx, style, (800., 900.), listing, true);
    // One pull request, looked up for a checkout on a device, then for one here.
    let now = Instant::now();
    view.update(cx, |view, _| {
        let places = [
            (Origin::Ssh("box".into()), "Old", now),
            (Origin::Local, "New", now + Duration::from_secs(60)),
        ];
        for (epoch, (origin, title, at)) in (0..).zip(places) {
            let cache = &mut view.menu.pr_cache;
            let token = Arc::new("token".into());
            cache.scope((epoch, 1, "boot".into()), token, "mona", origin);
            let input = Input {
                checkout: None,
                repo_key: Some("/repo/.git".into()),
                branch: "paging".into(),
            };
            cache.seed(input, read_pull(101, title, State::Open), at);
        }
    });
    let title = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| listed(view.read(cx), cx).0[0].title.clone())
    };
    follow(cx);
    assert_eq!(title(cx).as_deref(), Some("New"));
    // The checkout here is gone: the very next step shows what is left.
    view.update(cx, |view, _| view.menu.pr_cache.retain(|_| false));
    follow(cx);
    assert_eq!(title(cx).as_deref(), Some("Old"));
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
    let numbers = |cx: &mut VisualTestContext| numbers(&view, cx).0;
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
    // A plain frame: the cached sidebar was told, so it draws the number.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|_, cx| assert!(cx.global::<TextProbes>().0.contains_key(" #7")));
}

#[gpui::test]
fn a_mentioned_one_that_becomes_the_branchs_own_moves_the_heading(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (800., 900.), vec![99, 101], Vec::new());
    let list = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).front_pull_request_list(cx).unwrap())
    };
    let heading_and_first = |cx: &mut VisualTestContext| {
        ["pull-request-mentioned", "pull-request-0"].map(|key| cx.debug_bounds(key).unwrap())
    };
    let before = list(cx);
    assert!(!before.own);
    let [heading, first] = heading_and_first(cx);
    assert!(heading.bottom() <= first.top(), "every row is mentioned");

    // The lookup of the branch finds the newest, as the read knew it.
    view.update(cx, |view, _| {
        view.seed_chat_own_pull_request("p10", read_pull(101, "Change 101", State::Open));
    });
    follow(cx);
    let after = list(cx);
    assert_eq!((after.own, &after.rows), (true, &before.rows));
    // A plain frame: the cached sidebar is rebuilt only if it was told.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let [heading, first] = heading_and_first(cx);
    assert!(first.bottom() <= heading.top(), "the own one leads");
    assert!(heading.bottom() <= cx.debug_bounds("pull-request-1").unwrap().top());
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
    let total = |cx: &mut VisualTestContext| cx.update(|_, cx| listed(view.read(cx), cx).1);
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
