//! Pull requests whose state nothing knows, such as in a repository that the
//! signed-in account cannot read: a plain row that counts, and still read.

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

fn to_read(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| view.read(cx).sidebar_pulls_to_read(cx))
}

#[gpui::test]
fn one_the_account_cannot_read_has_a_plain_row_and_counts(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![private(4)]);
    // Its row shows before any read, and stays when GitHub answers that
    // there is no such pull request.
    for _ in 0..2 {
        assert!(cx.debug_bounds("pull-requests-section").is_some());
        assert_eq!(rows(cx), 1);
        assert!(cx.debug_bounds("pull-request-checks-0").is_none());
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let (rows, total) = view.pull_request_rows(cx);
                assert_eq!((rows[0].number, rows[0].title.as_deref()), (4, None));
                assert_eq!(total, 1);
                view.finish_read(Reader::Sidebar, &private(4).url, None);
            })
        });
        draw(cx);
    }
}

#[gpui::test]
fn unknown_ones_come_before_merged_ones(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![pull(101), private(4)]);
    assert_eq!(numbers(&view, cx), (vec![101, 4], 2));
    let merged = read_pull(101, "Old", State::Merged);
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.finish_read(Reader::Sidebar, &url(101), Some(merged));
        })
    });
    draw(cx);
    assert_eq!(numbers(&view, cx), (vec![4, 101], 2));
}

#[gpui::test]
fn a_new_one_gets_its_title_from_the_first_read(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![pull(101)]);
    assert_eq!(to_read(&view, cx), [url(101)]);
    read_open(&view, 101, cx);
    // The tick's follow step tells the cached sidebar; a plain frame draws.
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    let before = cx.update(|_, cx| sidebar.read(cx).renders);
    follow(cx);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.update(|_, cx| sidebar.read(cx).renders) > before);
    cx.update(|_, cx| {
        let (rows, _) = view.read(cx).pull_request_rows(cx);
        assert_eq!(rows[0].title.as_deref(), Some("Change 101"));
    });
}

#[gpui::test]
fn a_folded_section_counts_its_rows_and_reads_nothing(cx: &mut TestAppContext) {
    let (view, cx, _guards) = unread(cx, vec![pull(101), private(4)]);
    view.update(cx, |view, cx| {
        view.sidebar_pull_requests_folded = true;
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("pull-requests-count").is_some());
    assert_eq!(numbers(&view, cx).1, 2);
    assert!(to_read(&view, cx).is_empty());
}
