//! The pull requests section of the sidebar: which pull requests it lists
//! for the chat in front, that every layout draws it, that it never
//! pushes the agents list out of view, and what its clicks do.

use super::*;
use crate::{
    chat::{
        Route, Surface, Target,
        rail_pulls::Reader,
        tests::{AttachedGuard, apply_for_test, reconcile_for_test},
    },
    config::{Density, LayoutMode, Style},
    orchestrator::{
        DetailTab, Item, ItemKey, PrStatus, Provider, PullRequest as ListedPull, SourceKey,
    },
    pull_request::State,
    sidebar::ActivityPanel,
};
use gpui::{TestAppContext, VisualTestContext};
use sheprd_chat_protocol::{EndpointId, PullRequest};
use std::collections::HashMap;

const REPO: &str = "acme/app";

fn pull(number: u64) -> PullRequest {
    PullRequest::new(REPO, number, Vec::new()).unwrap()
}

fn url(number: u64) -> String {
    PullRequest::url_of(REPO, number)
}

fn target(pane: &str) -> Target {
    Target {
        existing: None,
        endpoint: "0123456789abcdef0123456789abcdef"
            .parse::<EndpointId>()
            .unwrap(),
        pane_id: pane.into(),
        route: Route::Local,
        surface: Surface::Herdr,
    }
}

fn shell_pane(pane: &str, workspace: &str) -> ClientShellPane {
    ClientShellPane {
        pane_id: pane.into(),
        workspace_id: workspace.into(),
        tab_id: format!("{workspace}:t1"),
        label: None,
        cwd: None,
        foreground_cwd: None,
        focused: false,
        right_click_passthrough: false,
    }
}

fn listed_item(number: u64, title: &str, state: &str) -> Item {
    Item {
        key: ItemKey {
            source: SourceKey {
                provider: Provider::Github,
                host: "github.com".into(),
                repository: REPO.into(),
            },
            native_id: format!("pr/{number}"),
        },
        identifier: format!("#{number}"),
        title: title.into(),
        description: None,
        acceptance: None,
        state: state.into(),
        url: Some(url(number)),
        author: None,
        assignee: None,
        labels: Vec::new(),
        parent_id: None,
        blocked_by: Vec::new(),
        priority: None,
        created_at: None,
        updated_at: None,
        pull_request: Some(ListedPull {
            number,
            additions: None,
            deletions: None,
            base_ref: "main".into(),
            head_ref: format!("pr-{number}"),
            base_sha: String::new(),
            head_sha: String::new(),
            head_repository: None,
        }),
        activity: None,
    }
}

/// What a read of `number` from GitHub finds.
fn read_pull(number: u64, title: &str, state: State) -> crate::pull_request::PullRequest {
    let mut read = crate::pull_request::fixture().unwrap();
    read.number = number;
    read.url = url(number);
    read.title = title.into();
    read.state = state;
    read
}

/// Ends a read of `number` that found it open.
fn read_open(view: &Entity<SheprdWindow>, number: u64, cx: &mut VisualTestContext) {
    let found = read_pull(number, &format!("Change {number}"), State::Open);
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.finish_read(Reader::Sidebar, &url(number), Some(found));
        })
    });
}

/// A window whose workspace `w0` is in front, with the chat in front there
/// listing `first`, another in `w0` listing `second`, and one in `w1` listing
/// #999.
fn open(
    cx: &mut TestAppContext,
    mode: LayoutMode,
    size_px: (f32, f32),
    first: Vec<u64>,
    second: Vec<u64>,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    open_with(cx, mode, size_px, (first, second), true)
}

/// [`open`], with the activity bar on or off from the start.
fn open_with(
    cx: &mut TestAppContext,
    mode: LayoutMode,
    size_px: (f32, f32),
    (first, second): (Vec<u64>, Vec<u64>),
    activity_bar: bool,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    let listing = vec![
        (target("p10"), first.into_iter().map(pull).collect()),
        (target("p11"), second.into_iter().map(pull).collect()),
        (target("p20"), vec![pull(999)]),
    ];
    open_listing(cx, mode, size_px, listing, activity_bar)
}

/// The fixture window, a local host with workspaces `w0` and `w1` and three
/// panes, in `mode`.
fn window_of(
    window: &mut Window,
    cx: &mut Context<SheprdWindow>,
    mode: LayoutMode,
    activity_bar: bool,
) -> SheprdWindow {
    let mut view = fixture_window(window, cx);
    view.config.layout.mode = mode;
    view.config.sidebar_style.activity_bar = activity_bar;
    view.endpoints[0].connection.target = ConnectTarget::Local;
    let mut snap = snapshot(4);
    snap.focused_workspace_id = Some("w0".into());
    snap.focused_pane_id = Some("p10".into());
    snap.panes = vec![
        shell_pane("p10", "w0"),
        shell_pane("p11", "w0"),
        shell_pane("p20", "w1"),
    ];
    view.live.snapshot = Some(Arc::new(snap));
    view.live.status = crate::state::ConnectionStatus::Connected;
    view.live.local_daemon_peer = true;
    view.live.supports_surface = true;
    view.endpoints[0].live = view.live.clone();
    view
}

/// [`open_with`], with the chats to attach given as they are, and each
/// pull request they list read as open.
fn open_listing(
    cx: &mut TestAppContext,
    mode: LayoutMode,
    size_px: (f32, f32),
    listing: Vec<(Target, Vec<PullRequest>)>,
    activity_bar: bool,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    let listed: Vec<u64> = listing
        .iter()
        .flat_map(|(_, pulls)| pulls.iter().map(|pull| pull.number))
        .collect();
    let (view, cx, guards) = open_unread(cx, mode, size_px, listing, activity_bar);
    for number in listed {
        read_open(&view, number, cx);
    }
    draw(cx);
    (view, cx, guards)
}

/// [`open_listing`] before any read: nothing knows the state of what the
/// chats list.
fn open_unread(
    cx: &mut TestAppContext,
    mode: LayoutMode,
    size_px: (f32, f32),
    listing: Vec<(Target, Vec<PullRequest>)>,
    activity_bar: bool,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    let (view, cx) =
        cx.add_window_view(move |window, cx| window_of(window, cx, mode, activity_bar));
    let guards =
        cx.update(|_, cx| view.update(cx, |view, _| view.chats.attach_listing_for_test(listing)));
    cx.simulate_resize(size(px(size_px.0), px(size_px.1)));
    draw(cx);
    (view, cx, guards)
}

/// What the window's tick does for the section: refresh its list.
fn follow(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        if let Some(Some(view)) = window.root::<SheprdWindow>() {
            view.update(cx, |view, cx| view.follow_pull_requests(cx));
        }
    });
}

fn draw(cx: &mut VisualTestContext) {
    follow(cx);
    cx.run_until_parked();
    for _ in 0..2 {
        cx.update(|window, cx| full_draw(window, cx).clear(cx));
    }
}

fn rows(cx: &mut VisualTestContext) -> usize {
    (0..80)
        .take_while(|index| {
            let key: &'static str = Box::leak(format!("pull-request-{index}").into_boxed_str());
            cx.debug_bounds(key).is_some()
        })
        .count()
}

/// Brings `workspace` to the front, with its first pane in use.
fn focus(view: &Entity<SheprdWindow>, workspace: &str, cx: &mut VisualTestContext) {
    let pane = view.read_with(cx, |view, _| {
        let snap = view.live.snapshot.as_deref().unwrap();
        let mut panes = snap.panes.iter();
        panes
            .find(|pane| pane.workspace_id == workspace)
            .map(|pane| pane.pane_id.clone())
    });
    focus_pane(view, workspace, pane.as_deref(), cx);
}

/// Brings `workspace` to the front with `pane` in use.
fn focus_pane(
    view: &Entity<SheprdWindow>,
    workspace: &str,
    pane: Option<&str>,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
            snap.focused_workspace_id = Some(workspace.into());
            snap.focused_pane_id = pane.map(str::to_owned);
            view.live.snapshot = Some(Arc::new(snap));
            cx.notify();
        })
    });
    draw(cx);
}

/// The numbers of the rows, in order, and the heading's count.
fn numbers(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> (Vec<u64>, usize) {
    cx.update(|_, cx| {
        let (rows, total) = view.read(cx).pull_request_rows(cx);
        (rows.iter().map(|row| row.number).collect(), total)
    })
}

fn seed_listed(
    view: &Entity<SheprdWindow>,
    items: Vec<Item>,
    statuses: HashMap<(String, u64), PrStatus>,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, cx| {
        view.update(cx, |window, cx| {
            let id = window.sections_view(cx);
            window.activity.section_view = Some(id);
            let specs = window.repo_specs();
            let orchestrator = window.section_view().unwrap();
            orchestrator.update(cx, |view, cx| {
                view.set_repos(specs, cx);
                view.seed_test_snapshot(items, Vec::new(), Vec::new(), cx);
                view.seed_test_statuses(statuses, cx);
            });
            cx.notify();
        });
    });
    draw(cx);
}

#[gpui::test]
fn the_section_lists_the_chat_in_front_and_follows_the_selection(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![103, 101],
        vec![102, 101],
    );
    // Not the other chat of the workspace, nor that of another workspace.
    assert_eq!(rows(cx), 2);
    assert_eq!(numbers(&view, cx), (vec![101, 103], 2));
    focus_pane(&view, "w0", Some("p11"), cx);
    assert_eq!(numbers(&view, cx), (vec![101, 102], 2));
    focus(&view, "w1", cx);
    assert_eq!(rows(cx), 1);
    assert_eq!(numbers(&view, cx), (vec![999], 1));
}

#[gpui::test]
fn a_pane_with_no_chat_keeps_the_list_of_the_chat_last_in_front(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        vec![102],
    );
    view.update(cx, |view, _| {
        let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
        snap.panes.push(shell_pane("p12", "w0"));
        snap.panes.push(shell_pane("p21", "w1"));
        view.live.snapshot = Some(Arc::new(snap));
    });
    focus_pane(&view, "w0", Some("p11"), cx);
    focus_pane(&view, "w0", Some("p12"), cx);
    assert_eq!(numbers(&view, cx), (vec![102], 1), "p11 was last in front");
    // No chat was in front in w1 yet, so its shell shows no section.
    focus_pane(&view, "w1", Some("p21"), cx);
    assert!(cx.debug_bounds("pull-requests-section").is_none());
    // Each workspace remembers its own.
    focus_pane(&view, "w0", Some("p12"), cx);
    assert_eq!(numbers(&view, cx), (vec![102], 1));
}

#[gpui::test]
fn no_pull_requests_hides_the_whole_section(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        Vec::new(),
        Vec::new(),
    );
    assert!(cx.debug_bounds("pull-requests-section").is_none());
    assert!(cx.debug_bounds("header-pull-requests").is_none());
    focus(&view, "w1", cx);
    assert!(cx.debug_bounds("pull-requests-section").is_some());
}

#[gpui::test]
fn every_layout_draws_the_section_between_the_spaces_and_the_agents(cx: &mut TestAppContext) {
    let modes = [
        LayoutMode::new(Density::Normal, Style::Flat),
        LayoutMode::Superset,
        LayoutMode::Orca,
        LayoutMode::Minimal,
    ];
    for mode in modes {
        let (_view, cx, _guards) = open(cx, mode, (800., 900.), vec![101], vec![102]);
        let spaces = cx.debug_bounds("spaces-section").unwrap();
        let section = cx.debug_bounds("pull-requests-section").unwrap();
        let agents = cx.debug_bounds("agents-section").unwrap();
        assert!(spaces.bottom() <= section.top(), "{mode:?}");
        assert!(section.bottom() <= agents.top(), "{mode:?}");
        let row = cx.debug_bounds("pull-request-0").unwrap();
        assert!(row.left() >= section.left() && row.right() <= section.right());
    }
}

#[gpui::test]
fn a_long_list_scrolls_inside_the_section_and_leaves_the_agents_in_view(cx: &mut TestAppContext) {
    let many: Vec<u64> = (1..=30).collect();
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 500.),
        many,
        Vec::new(),
    );
    let sidebar = cx.debug_bounds("sidebar").unwrap();
    let section = cx.debug_bounds("pull-requests-section").unwrap();
    let agents = cx.debug_bounds("agents-section").unwrap();
    assert!(section.size.height <= sidebar.size.height * 0.31);
    assert!(agents.size.height > px(20.), "the agents list kept room");
    assert!(agents.bottom() <= sidebar.bottom());
    // More rows than fit: a late row lies below the list's edge until the
    // wheel scrolls the list, and the first row leaves it.
    let list = cx.debug_bounds("pull-requests-scroll").unwrap();
    let before = cx.debug_bounds("pull-request-29").unwrap();
    assert!(before.top() >= list.bottom(), "the late row starts hidden");
    let first = cx.debug_bounds("pull-request-0").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-5000.))),
        ..Default::default()
    });
    draw(cx);
    let after = cx.debug_bounds("pull-request-29").unwrap();
    assert!(
        after.bottom() <= list.bottom() + px(1.),
        "the late row scrolled in"
    );
    assert!(cx.debug_bounds("pull-request-0").unwrap().top() < first.top());
    // The measured height is what the split's drag leaves out.
    view.read_with(cx, |view, _| {
        let measured = view.sidebar_pull_requests_height.get();
        assert!((measured - f32::from(section.size.height)).abs() < 1.);
    });
}

#[gpui::test]
fn the_heading_folds_the_list_to_a_count_and_unfolds_it(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 1400.),
        (101..119).collect(),
        Vec::new(),
    );
    assert!(cx.debug_bounds("pull-requests-count").is_none());
    // Drawn as the app draws: the cached sidebar redraws only when told.
    let cached = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let heading = cx.debug_bounds("header-pull-requests").unwrap();
    cx.simulate_click(heading.center(), Modifiers::default());
    cached(cx);
    // Pressing it changed state at once, before anything else ran.
    view.read_with(cx, |view, _| assert!(view.sidebar_pull_requests_folded));
    assert_eq!(rows(cx), 0);
    assert!(cx.debug_bounds("pull-requests-count").is_some());
    // The heading stayed under the pointer: the agents took the room the
    // list gave back, so a second click at the same place unfolds it.
    let folded = cx.debug_bounds("header-pull-requests").unwrap();
    assert!(
        (folded.top() - heading.top()).abs() < px(1.),
        "{folded:?} {heading:?}"
    );
    cx.simulate_click(heading.center(), Modifiers::default());
    cached(cx);
    assert_eq!(rows(cx), 18);
    assert!(cx.debug_bounds("pull-requests-count").is_none());
}

#[gpui::test]
fn a_row_with_no_status_opens_the_pull_request_page(cx: &mut TestAppContext) {
    let (_view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        Vec::new(),
    );
    // The Pull requests page does not list it: the row, from a read, shows
    // the number, the title and the check mark, with no reviewer line.
    assert!(cx.debug_bounds("pull-request-checks-0").is_some());
    assert!(cx.debug_bounds("pull-request-reviewers-0").is_none());
    let row = cx.debug_bounds("pull-request-0").unwrap();
    cx.simulate_click(row.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some(url(101).as_str()));
}

fn status() -> PrStatus {
    serde_json::from_value(serde_json::json!({
        "review": "ChangesRequested",
        "requested": ["team/ui"],
        "reviewed": [{"name": "sam", "state": "ChangesRequested"}],
        "checks": [{"name": "test", "state": "Failed"}],
    }))
    .unwrap()
}

#[gpui::test]
fn merged_and_closed_ones_come_last_and_a_click_opens_the_detail_view(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        vec![99, 100, 101, 102],
        Vec::new(),
    );
    seed_listed(
        &view,
        vec![
            listed_item(99, "Dropped", "closed"),
            listed_item(100, "Old", "merged"),
            listed_item(101, "Base", "open"),
            listed_item(102, "Paging", "draft"),
        ],
        HashMap::from([((REPO.to_owned(), 101), status())]),
        cx,
    );
    // Only the text and the marks: no second line.
    assert_eq!(rows(cx), 4);
    assert_eq!(numbers(&view, cx), (vec![101, 102, 99, 100], 4));
    assert!(cx.debug_bounds("pull-request-reviewers-0").is_none());
    let row = cx.debug_bounds("pull-request-1").unwrap();
    cx.simulate_click(row.origin + point(px(30.), px(6.)), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let window = view.read(cx);
        assert_eq!(window.activity_panel(), ActivityPanel::PullRequests);
        let orchestrator = window.section_view().unwrap();
        let key = listed_item(102, "", "open").key.canonical();
        assert_eq!(orchestrator.read(cx).open_detail_key(), Some(key.as_str()));
        assert_eq!(
            orchestrator.read(cx).open_detail_tab(),
            Some(DetailTab::Conversation)
        );
    });
}

#[gpui::test]
fn the_split_drag_leaves_out_the_sections_height(cx: &mut TestAppContext) {
    use crate::sidebar::SidebarDrag;
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        Vec::new(),
    );
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(800.)));
    let at = point(px(10.), px(400.));
    let split = |view: &mut SheprdWindow, section: f32, window: &Window| {
        view.sidebar_pull_requests_height.set(section);
        view.follow_sidebar_edge(SidebarDrag::Split, at, bounds, window);
        view.sidebar_split.unwrap()
    };
    cx.update(|window, cx| {
        view.update(cx, |view, _| {
            let footer = if view.device_footer_shown() {
                crate::sidebar::DEVICE_FOOTER_HEIGHT
            } else {
                0.
            };
            // The edge at 400 px, with a 100 px section above the agents,
            // divides what is left, not the height the section is part of.
            let with = split(view, 100., window);
            assert!((with - (400. - 3. - 100.) / (800. - 6. - footer - 100.)).abs() < 1e-4);
            let without = split(view, 0., window);
            assert!((without - (400. - 3.) / (800. - 6. - footer)).abs() < 1e-4);
            assert!(with < without);
        })
    });
}

#[gpui::test]
fn the_devices_layout_has_no_pull_requests_section(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        vec![102],
    );
    assert!(cx.debug_bounds("pull-requests-section").is_some());
    view.read_with(cx, |view, _| {
        assert!(view.sidebar_pull_requests_height.get() > 0.);
    });
    // Switching to Devices leaves no section and no stale height for the
    // split's drag.
    view.update(cx, |view, cx| {
        view.config.layout.mode = LayoutMode::Devices;
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("pull-requests-section").is_none());
    view.read_with(cx, |view, _| {
        assert_eq!(view.sidebar_pull_requests_height.get(), 0.);
        assert!(!view.sidebar_wants_pull_requests());
        assert!(!view.sidebar_shows_pull_requests());
    });
}

#[gpui::test]
fn a_new_pull_request_shows_without_a_forced_redraw(cx: &mut TestAppContext) {
    let (view, cx, mut guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        Vec::new(),
    );
    assert_eq!(rows(cx), 1);
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    let before = cx.update(|_, cx| sidebar.read(cx).renders);
    read_open(&view, 102, cx);
    guards[0].add_pull_request(pull(102));
    // The chat's update, the window's hook for it, then the frame that
    // follows: a plain draw, which reuses the cached sidebar unless it was
    // told its section changed. (The fixture cannot run chat discovery, so
    // this test calls the hook itself; the next test goes through the tick.)
    for _ in 0..400 {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                apply_for_test(&mut view.chats);
                view.follow_pull_requests(cx);
            });
            window.draw(cx).clear(cx);
        });
        if cx.update(|_, cx| view.read(cx).pull_request_rows(cx).1) == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(cx.update(|_, cx| view.read(cx).pull_request_rows(cx).1), 2);
    let after = cx.update(|_, cx| sidebar.read(cx).renders);
    assert!(after > before, "the cached sidebar was not redrawn");
    draw(cx);
    assert_eq!(rows(cx), 2);
}

#[gpui::test]
fn a_merge_moves_the_row_down_in_the_cached_sidebar(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        vec![101, 102],
        Vec::new(),
    );
    seed_listed(
        &view,
        vec![
            listed_item(101, "Base", "open"),
            listed_item(102, "Paging", "open"),
        ],
        HashMap::new(),
        cx,
    );
    assert_eq!(rows(cx), 2);
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    let before = cx.update(|_, cx| sidebar.read(cx).renders);
    cx.update(|window, cx| {
        let orchestrator = view.read(cx).section_view().unwrap();
        orchestrator.update(cx, |orchestrator, cx| {
            orchestrator.seed_test_snapshot(
                vec![
                    listed_item(101, "Base", "merged"),
                    listed_item(102, "Paging", "open"),
                ],
                Vec::new(),
                Vec::new(),
                cx,
            );
        });
        view.update(cx, |view, cx| view.follow_pull_requests(cx));
        window.draw(cx).clear(cx);
    });
    let after = cx.update(|_, cx| sidebar.read(cx).renders);
    assert!(after > before, "the cached sidebar was not redrawn");
    assert_eq!(numbers(&view, cx), (vec![102, 101], 2));
    assert_eq!(rows(cx), 2);
}

#[gpui::test]
fn a_read_gives_a_row_its_title_and_moves_a_merged_one_down(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        vec![101, 102],
        Vec::new(),
    );
    assert_eq!(rows(cx), 2);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.finish_read(
                Reader::Sidebar,
                &url(101),
                Some(read_pull(101, "Old", State::Merged)),
            );
            view.finish_read(
                Reader::Sidebar,
                &url(102),
                Some(read_pull(102, "Paging", State::Open)),
            );
            view.follow_pull_requests(cx);
        });
        window.draw(cx).clear(cx);
    });
    assert_eq!(rows(cx), 2);
    cx.update(|_, cx| {
        let (rows, total) = view.read(cx).pull_request_rows(cx);
        assert_eq!(total, 2);
        let titles: Vec<_> = rows
            .iter()
            .map(|row| (row.number, row.title.as_deref()))
            .collect();
        assert_eq!(titles, [(102, Some("Paging")), (101, Some("Old"))]);
    });
}

fn tick(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| view.update(cx, |view, cx| view.poll_orchestrators(window, cx)));
}

#[gpui::test]
fn the_view_starts_with_the_activity_bar_off_when_the_section_has_rows(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open_with(cx, style, (800., 900.), (vec![101], Vec::new()), false);
    tick(&view, cx);
    cx.update(|_, cx| {
        let window = view.read(cx);
        assert!(window.activity.section_view.is_some(), "the view started");
        assert_eq!(window.orchestrators.len(), 1);
        assert!(!window.activity_bar_shown(), "the bar stays hidden");
    });
}

#[gpui::test]
fn the_view_does_not_start_with_the_bar_off_and_no_rows(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open_with(cx, style, (800., 900.), (Vec::new(), Vec::new()), false);
    tick(&view, cx);
    cx.update(|_, cx| assert!(view.read(cx).orchestrators.is_empty()));
}

#[gpui::test]
fn the_sidebar_section_keeps_the_fast_refresh_only_while_it_shows_rows(cx: &mut TestAppContext) {
    use crate::orchestrator::{ViewId, on_screen};
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (800., 900.), vec![101], Vec::new());
    let id = ViewId::test(1);
    // Unfolded with a row: on screen, though no full page shows.
    let shows = view.read_with(cx, |view, _| view.sidebar_shows_pull_requests());
    assert!(shows);
    assert!(on_screen(id, None, Some(id), shows));
    // Folded: the slow period.
    view.update(cx, |view, _| view.sidebar_pull_requests_folded = true);
    let folded = view.read_with(cx, |view, _| view.sidebar_shows_pull_requests());
    assert!(!folded);
    assert!(!on_screen(id, None, Some(id), folded));
    // Folded, but the full page shows it: still fast.
    assert!(on_screen(id, Some(id), Some(id), folded));
    // Empty: the workspace in front has none.
    view.update(cx, |view, _| view.sidebar_pull_requests_folded = false);
    focus(&view, "w2", cx);
    let empty = view.read_with(cx, |view, _| view.sidebar_shows_pull_requests());
    assert!(!empty);
    assert!(!on_screen(id, None, Some(id), empty));
}

fn all_targets() -> Vec<Target> {
    vec![target("p10"), target("p11"), target("p20")]
}

#[gpui::test]
fn a_chat_set_aside_for_room_keeps_its_rows(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        vec![102],
    );
    assert_eq!(rows(cx), 1);
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            reconcile_for_test(
                &mut view.chats,
                vec![target("p11"), target("p20")],
                all_targets(),
            );
            assert!(view.chats.has_resting("p10"), "p10 was set aside");
            assert!(view.chats.pane("p10").is_none());
        })
    });
    draw(cx);
    assert_eq!(rows(cx), 1, "its rows and the count stay");
    view.read_with(cx, |view, cx| {
        assert_eq!(view.pull_request_rows(cx).1, 1);
    });
}

#[gpui::test]
fn the_branchs_pull_request_shows_for_a_chat_that_names_none(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        Vec::new(),
        vec![102],
    );
    assert_eq!(rows(cx), 0);
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            // w3 holds the repository's main checkout: the chat runs there,
            // beside a shell.
            let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
            snap.panes = vec![shell_pane("p30", "w3"), shell_pane("p10", "w3")];
            view.live.snapshot = Some(Arc::new(snap));
            let mut pr = crate::pull_request::fixture().unwrap();
            pr.number = 8;
            view.seed_chat_own_pull_request("p10", pr);
        })
    });
    // With no chat in front, the branch's alone gives no section.
    focus_pane(&view, "w3", Some("p30"), cx);
    assert_eq!(rows(cx), 0);
    focus_pane(&view, "w3", Some("p10"), cx);
    assert_eq!(rows(cx), 1, "as the chat's right pane lists it");
}

mod checks;
mod follow;
mod text;
mod unknown;
