//! The merge button of a row: which rows show it, and that a click opens the
//! pull request's merge methods on the Pull requests page, never a merge.

use super::*;
use sheprd_github::pull_request::MergeState;

/// Approved, checks passed, and GitHub would merge it now.
fn ready() -> PrStatus {
    let mut status: PrStatus = serde_json::from_value(serde_json::json!({
        "review": "Approved",
        "requested": [],
        "reviewed": [{"name": "sam", "state": "Approved"}],
        "checks": [{"name": "test", "state": "Passed"}],
    }))
    .unwrap();
    status.merge = MergeState::Clean;
    status
}

fn open_ready(
    cx: &mut TestAppContext,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    let (view, cx, guards) = open(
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
        HashMap::from([
            ((REPO.to_owned(), 101), ready()),
            ((REPO.to_owned(), 102), status()),
        ]),
        cx,
    );
    (view, cx, guards)
}

#[gpui::test]
fn only_a_row_that_can_merge_shows_the_merge_button(cx: &mut TestAppContext) {
    let (_view, cx, _guards) = open_ready(cx);
    assert!(cx.debug_bounds("pull-request-merge-0").is_some());
    // #102 has a changes request and a failed check.
    assert!(cx.debug_bounds("pull-request-merge-1").is_none());
}

#[gpui::test]
fn the_merge_button_opens_the_merge_methods_and_merges_nothing(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open_ready(cx);
    let button = cx.debug_bounds("pull-request-merge-0").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let window = view.read(cx);
        assert_eq!(window.activity_panel(), ActivityPanel::PullRequests);
        let orchestrator = window.section_view().unwrap();
        let orchestrator = orchestrator.read(cx);
        let key = listed_item(101, "", "open").key.canonical();
        assert_eq!(orchestrator.open_detail_key(), Some(key.as_str()));
        assert_eq!(
            orchestrator.open_detail_tab(),
            Some(DetailTab::Conversation)
        );
        // Only the methods open. Picking one asks for the confirmation.
        assert!(orchestrator.merge_methods_asked());
    });
    assert_eq!(cx.opened_url(), None, "the page opened in the app");
}

#[gpui::test]
fn a_row_click_does_not_open_the_merge_methods(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open_ready(cx);
    let row = cx.debug_bounds("pull-request-0").unwrap();
    cx.simulate_click(row.origin + point(px(30.), px(6.)), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let orchestrator = view.read(cx).section_view().unwrap();
        assert!(orchestrator.read(cx).open_detail_key().is_some());
        assert!(!orchestrator.read(cx).merge_methods_asked());
    });
}

#[gpui::test]
fn without_the_pull_requests_page_the_merge_button_opens_the_address(cx: &mut TestAppContext) {
    let (view, cx, _guards) = open_ready(cx);
    cx.update(|_, cx| {
        view.update(cx, |window, cx| {
            window.config.sidebar_style.activity_bar = false;
            cx.notify();
        })
    });
    draw(cx);
    let button = cx.debug_bounds("pull-request-merge-0").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some(url(101).as_str()));
}
