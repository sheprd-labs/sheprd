//! The pull requests section of the sidebar: which pull requests it lists
//! for the selected workspace, that every layout draws it, that it never
//! pushes the agents list out of view, and what its clicks do.

use super::*;
use crate::{
    chat::{
        Route, Surface, Target,
        tests::{AttachedGuard, apply_for_test, reconcile_for_test},
    },
    config::{Density, LayoutMode, Style},
    orchestrator::{
        DetailTab, Item, ItemKey, PrStatus, Provider, PullRequest as ListedPull, SourceKey,
    },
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

/// A window whose workspace `w0` is in front, with a chat in `w0` listing
/// `first`, another in `w0` listing `second`, and one in `w1` listing #999.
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

/// [`open_with`], with the chats to attach given as they are.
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
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = fixture_window(window, cx);
        view.config.layout.mode = mode;
        view.config.sidebar_style.activity_bar = activity_bar;
        view.endpoints[0].connection.target = ConnectTarget::Local;
        let mut snap = snapshot(4);
        snap.focused_workspace_id = Some("w0".into());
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
    });
    let guards =
        cx.update(|_, cx| view.update(cx, |view, _| view.chats.attach_listing_for_test(listing)));
    cx.simulate_resize(size(px(size_px.0), px(size_px.1)));
    draw(cx);
    (view, cx, guards)
}

fn draw(cx: &mut VisualTestContext) {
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

fn focus(view: &Entity<SheprdWindow>, workspace: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
            snap.focused_workspace_id = Some(workspace.into());
            view.live.snapshot = Some(Arc::new(snap));
            cx.notify();
        })
    });
    draw(cx);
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
fn the_section_lists_the_selected_workspaces_chats_and_follows_the_selection(
    cx: &mut TestAppContext,
) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![103, 101],
        vec![102, 101],
    );
    // Three pull requests of two chats, the shared one once; #999 is in w1.
    assert_eq!(rows(cx), 3);
    assert!(cx.debug_bounds("pull-requests-section").is_some());
    focus(&view, "w1", cx);
    assert_eq!(rows(cx), 1);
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
        (800., 900.),
        vec![101, 102],
        Vec::new(),
    );
    assert!(cx.debug_bounds("pull-requests-count").is_none());
    let heading = cx.debug_bounds("header-pull-requests").unwrap();
    cx.simulate_click(heading.center(), Modifiers::default());
    draw(cx);
    // Pressing it changed state at once, before anything else ran.
    view.read_with(cx, |view, _| assert!(view.sidebar_pull_requests_folded));
    assert_eq!(rows(cx), 0);
    assert!(cx.debug_bounds("pull-requests-count").is_some());
    // The list gave its room back, so the heading moved.
    let heading = cx.debug_bounds("header-pull-requests").unwrap();
    cx.simulate_click(heading.center(), Modifiers::default());
    draw(cx);
    assert_eq!(rows(cx), 2);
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
    // Nothing lists it in the app: the row, like the rail's, shows only the
    // number and the repository, with no check mark and no reviewer line.
    assert!(cx.debug_bounds("pull-request-checks-0").is_none());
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
fn a_listed_row_shows_its_marks_and_a_click_opens_the_detail_view(cx: &mut TestAppContext) {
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
        HashMap::from([((REPO.to_owned(), 102), status())]),
        cx,
    );
    assert!(cx.debug_bounds("pull-request-checks-0").is_none());
    assert!(cx.debug_bounds("pull-request-checks-1").is_some());
    assert!(cx.debug_bounds("pull-request-reviewers-1").is_some());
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
fn a_click_on_the_check_mark_opens_the_checks_page(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        vec![102],
        Vec::new(),
    );
    seed_listed(
        &view,
        vec![listed_item(102, "Paging", "open")],
        HashMap::from([((REPO.to_owned(), 102), status())]),
        cx,
    );
    let mark = cx.debug_bounds("pull-request-checks-0").unwrap();
    cx.simulate_click(mark.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let orchestrator = view.read(cx).section_view().unwrap();
        assert_eq!(
            orchestrator.read(cx).open_detail_tab(),
            Some(DetailTab::Checks)
        );
    });
    assert_eq!(cx.opened_url(), None, "the page opened in the app");
}

#[gpui::test]
fn a_click_on_the_check_mark_outside_the_app_opens_its_checks_address(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        vec![102],
        Vec::new(),
    );
    // With the activity bar off the app lists nothing, so the checks open
    // at their address.
    seed_listed(
        &view,
        vec![listed_item(102, "Paging", "open")],
        HashMap::from([((REPO.to_owned(), 102), status())]),
        cx,
    );
    cx.update(|_, cx| {
        view.update(cx, |window, cx| {
            window.config.sidebar_style.activity_bar = false;
            cx.notify();
        })
    });
    draw(cx);
    let mark = cx.debug_bounds("pull-request-checks-0").unwrap();
    cx.simulate_click(mark.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(format!("{}/checks", url(102)).as_str())
    );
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
fn a_changed_status_redraws_the_cached_sidebar(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        vec![102],
        Vec::new(),
    );
    seed_listed(
        &view,
        vec![listed_item(102, "Paging", "open")],
        HashMap::new(),
        cx,
    );
    assert!(cx.debug_bounds("pull-request-checks-0").is_none());
    cx.update(|window, cx| {
        let orchestrator = view.read(cx).section_view().unwrap();
        orchestrator.update(cx, |orchestrator, cx| {
            orchestrator
                .seed_test_statuses(HashMap::from([((REPO.to_owned(), 102), status())]), cx);
        });
        view.update(cx, |view, cx| view.follow_pull_requests(cx));
        window.draw(cx).clear(cx);
    });
    assert!(cx.debug_bounds("pull-request-checks-0").is_some());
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
    assert_eq!(rows(cx), 2);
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
    assert_eq!(rows(cx), 2, "its rows and the count stay");
    view.read_with(cx, |view, cx| {
        assert_eq!(view.pull_request_rows(cx).1, 2);
    });
}

#[gpui::test]
fn a_branch_pull_request_shows_the_section_with_no_chat(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        vec![102],
    );
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            // No chat runs in w3, which holds the repository's main checkout.
            reconcile_for_test(&mut view.chats, vec![target("p20")], all_targets());
            let mut snap = (*view.live.snapshot.clone().unwrap()).clone();
            snap.focused_workspace_id = Some("w3".into());
            snap.panes.push(shell_pane("p30", "w3"));
            view.live.snapshot = Some(Arc::new(snap));
            let mut pr = crate::pull_request::fixture().unwrap();
            pr.number = 8;
            view.seed_chat_own_pull_request("p30", pr);
            cx.notify();
        })
    });
    draw(cx);
    assert_eq!(rows(cx), 1, "the branch's pull request alone");
    // Without a branch pull request the same workspace shows nothing.
    focus(&view, "w2", cx);
    assert_eq!(rows(cx), 0);
}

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
    assert_eq!(cx.update(|_, cx| view.read(cx).pull_request_rows(cx).1), 50);
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    let before = cx.update(|_, cx| sidebar.read(cx).renders);
    guards[0].add_pull_request(pull(51));
    for _ in 0..400 {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                apply_for_test(&mut view.chats);
                view.follow_pull_requests(cx);
            });
            window.draw(cx).clear(cx);
        });
        if cx.update(|_, cx| view.read(cx).pull_request_rows(cx).1) == 51 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (drawn, total) = cx.update(|_, cx| view.read(cx).pull_request_rows(cx));
    assert_eq!((drawn.len(), total), (50, 51));
    let after = cx.update(|_, cx| sidebar.read(cx).renders);
    assert!(after > before, "the count was not redrawn");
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
            let pr = crate::pull_request::fixture().unwrap();
            view.seed_chat_own_pull_request("p30", pr);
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
    for _ in 0..3 {
        run(cx);
    }
    draw(cx);
    assert_eq!(rebuilds(cx), settled, "unchanged ticks rebuilt the list");
    // A new selection changes its sources.
    focus(&view, "w2", cx);
    view.read_with(cx, |view, cx| view.pull_request_rows(cx));
    assert!(rebuilds(cx) > settled);
}

#[gpui::test]
fn a_moonframe_window_does_not_show_the_native_section(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (800., 900.),
        vec![101],
        Vec::new(),
    );
    view.read_with(cx, |view, _| assert!(view.sidebar_shows_pull_requests()));
    view.update(cx, |view, _| view.hosted = true);
    view.read_with(cx, |view, _| {
        assert!(view.sidebar_wants_pull_requests(), "it still has rows");
        assert!(!view.sidebar_shows_pull_requests(), "but no native sidebar");
    });
}

#[gpui::test]
fn the_window_tick_redraws_the_cached_sidebar_when_a_lookup_changes_a_row(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open(
        cx,
        LayoutMode::new(Density::Normal, Style::Flat),
        (1000., 900.),
        Vec::new(),
        Vec::new(),
    );
    // The branch's pull request lives in w3, where no chat runs, so the
    // tick's chat poll leaves it alone.
    show_branch_pull_request(&view, cx);
    draw(cx);
    assert_eq!(rows(cx), 1);
    let title = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).pull_request_rows(cx).0[0].title.clone())
    };
    let first = title(cx);
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    // The sidebar was last drawn from what the window reads now.
    let drawn_from = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            (
                sidebar.read(cx).pull_requests,
                view.read(cx).pull_requests_signature(cx),
            )
        })
    };
    let tick = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.tick(window, cx));
            window.draw(cx).clear(cx);
        });
    };
    tick(cx);
    let (seen, now) = drawn_from(cx);
    assert_eq!(seen, now);
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            // A new lookup of the branch finds another title.
            let mut pr = crate::pull_request::fixture().unwrap();
            pr.title = "A second title".into();
            view.seed_chat_own_pull_request("p30", pr);
        });
    });
    let (seen, now) = drawn_from(cx);
    assert_ne!(seen, now, "the lookup changed what the section reads");
    // Only the window's tick follows the section here.
    tick(cx);
    assert_ne!(title(cx), first, "the row has a new title");
    let (seen, now) = drawn_from(cx);
    assert_eq!(seen, now, "the tick did not follow the section");
}
