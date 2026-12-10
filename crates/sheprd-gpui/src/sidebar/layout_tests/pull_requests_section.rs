//! The pull requests section of the sidebar: which pull requests it lists
//! for the selected workspace, that every layout draws it, that it never
//! pushes the agents list out of view, and what its clicks do.

use super::*;
use crate::{
    chat::{Route, Surface, Target},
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
    Vec<Box<dyn std::any::Any>>,
) {
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = fixture_window(window, cx);
        view.config.layout.mode = mode;
        view.config.sidebar_style.activity_bar = true;
        view.endpoints[0].connection.target = ConnectTarget::Local;
        let mut snap = snapshot(3);
        snap.focused_workspace_id = Some("w0".into());
        snap.panes = vec![
            shell_pane("p10", "w0"),
            shell_pane("p11", "w0"),
            shell_pane("p20", "w1"),
        ];
        view.live.snapshot = Some(Arc::new(snap));
        view.live.status = crate::state::ConnectionStatus::Connected;
        view.live.supports_surface = true;
        view.endpoints[0].live = view.live.clone();
        view
    });
    let guards = cx.update(|_, cx| {
        view.update(cx, |view, _| {
            let guards = view.chats.attach_listing_for_test(vec![
                (target("p10"), first.into_iter().map(pull).collect()),
                (target("p11"), second.into_iter().map(pull).collect()),
                (target("p20"), vec![pull(999)]),
            ]);
            guards
                .into_iter()
                .map(|guard| Box::new(guard) as Box<dyn std::any::Any>)
                .collect::<Vec<_>>()
        })
    });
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
    // It holds more rows than show, so the list inside it scrolls.
    let list = cx.debug_bounds("pull-requests-scroll").unwrap();
    let last = cx.debug_bounds("pull-request-29");
    assert!(last.is_none_or(|last| last.bottom() > list.bottom() || last.top() >= list.top()));
    assert!(
        cx.debug_bounds("pull-request-0").unwrap().bottom() <= list.bottom(),
        "the first row shows"
    );
    drop(view);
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
