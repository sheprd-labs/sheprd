//! Pull requests whose state nothing knows, such as in a repository that the
//! signed-in account cannot read: no row, no count, and still read.

use super::*;

const PRIVATE: &str = "acme/private-repo";

fn private(number: u64) -> PullRequest {
    PullRequest::new(PRIVATE, number, Vec::new()).unwrap()
}

/// A window whose workspace in front lists `pulls`, none of them read yet.
fn unread(
    cx: &mut TestAppContext,
    pulls: Vec<PullRequest>,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    open_unread(cx, style, (800., 900.), vec![(target("p10"), pulls)], true)
}

fn numbers(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> (Vec<u64>, usize) {
    cx.update(|_, cx| {
        let (rows, total) = view.read(cx).pull_request_rows(cx);
        (rows.iter().map(|row| row.number).collect(), total)
    })
}

fn to_read(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| view.read(cx).sidebar_pulls_to_read(cx))
}

fn assert_hidden(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) {
    assert_eq!(rows(cx), 0);
    assert!(cx.debug_bounds("pull-requests-section").is_none());
    assert!(cx.debug_bounds("header-pull-requests").is_none());
    view.read_with(cx, |view, _| {
        assert_eq!(view.sidebar_pull_requests_height.get(), 0.);
        assert_eq!(view.pull_requests_folded_room(), 0.);
    });
}

#[gpui::test]
fn one_the_account_cannot_read_has_no_row_and_does_not_count(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![private(4), pull(101)]);
    read_open(&view, 101, cx);
    // GitHub answers that there is no such pull request.
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.finish_read(Reader::Sidebar, &private(4).url, None);
        })
    });
    draw(cx);
    assert_eq!(rows(cx), 1);
    assert_eq!(numbers(&view, cx), (vec![101], 1));
}

#[gpui::test]
fn a_list_of_only_unknown_ones_hides_the_whole_section(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![private(4)]);
    assert_hidden(&view, cx);
}

#[gpui::test]
fn a_new_one_gets_its_row_from_the_first_read(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![pull(101)]);
    assert_hidden(&view, cx);
    // No row, yet the section still asks for it.
    assert!(view.read_with(cx, |view, _| view.sidebar_shows_pull_requests()));
    assert_eq!(to_read(&view, cx), [url(101)]);
    read_open(&view, 101, cx);
    // The tick's follow step tells the cached sidebar; a plain frame draws.
    follow(cx);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(rows(cx), 1);
    cx.update(|_, cx| {
        let (rows, _) = view.read(cx).pull_request_rows(cx);
        assert_eq!(rows[0].title.as_deref(), Some("Change 101"));
    });
}

#[gpui::test]
fn a_folded_section_still_reads_the_unknown_ones_so_its_heading_can_show(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![pull(101), pull(102)]);
    view.update(cx, |view, cx| {
        view.sidebar_pull_requests_folded = true;
        cx.notify();
    });
    draw(cx);
    // Without these reads there would never be a heading to unfold.
    assert_hidden(&view, cx);
    assert_eq!(to_read(&view, cx), [url(102), url(101)]);
    read_open(&view, 101, cx);
    draw(cx);
    assert!(cx.debug_bounds("header-pull-requests").is_some());
    assert!(cx.debug_bounds("pull-requests-count").is_some());
    // Folded, one that is known waits until the section unfolds.
    assert_eq!(to_read(&view, cx), [url(102)]);
}
