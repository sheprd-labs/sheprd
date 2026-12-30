//! The check mark of a row: when it shows, and that its click opens the
//! checks, not the pull request.

use super::*;

const MARK: &str = "pull-request-checks-0";

/// A window whose workspace in front lists #102, read as open.
fn one(
    cx: &mut TestAppContext,
) -> (
    Entity<SheprdWindow>,
    &mut VisualTestContext,
    Vec<AttachedGuard>,
) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    open(cx, style, (1000., 900.), vec![102], Vec::new())
}

/// The Pull requests page lists #102, with `status` when it has read one.
fn list(view: &Entity<SheprdWindow>, status: Option<PrStatus>, cx: &mut VisualTestContext) {
    let statuses = status.map(|status| ((REPO.to_owned(), 102), status));
    seed_listed(
        view,
        vec![listed_item(102, "Paging", "open")],
        statuses.into_iter().collect(),
        cx,
    );
}

fn click_mark(cx: &mut VisualTestContext) {
    let mark = cx.debug_bounds(MARK).unwrap();
    cx.simulate_click(mark.center(), Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn a_click_on_the_mark_opens_the_checks_tab(cx: &mut TestAppContext) {
    let (view, cx, _guards) = one(cx);
    list(&view, Some(status()), cx);
    click_mark(cx);
    cx.update(|_, cx| {
        let orchestrator = view.read(cx).section_view().unwrap();
        assert_eq!(
            orchestrator.read(cx).open_detail_tab(),
            Some(DetailTab::Checks)
        );
    });
    assert_eq!(cx.opened_url(), None, "the checks opened in the app");
}

#[gpui::test]
fn a_click_on_the_mark_of_one_the_app_does_not_list_opens_its_checks_address(
    cx: &mut TestAppContext,
) {
    let (_view, cx, _guards) = one(cx);
    click_mark(cx);
    assert_eq!(cx.opened_url(), Some(format!("{}/checks", url(102))));
}

#[gpui::test]
fn a_click_on_the_mark_with_the_activity_bar_off_opens_its_checks_address(cx: &mut TestAppContext) {
    let (view, cx, _guards) = one(cx);
    list(&view, Some(status()), cx);
    cx.update(|_, cx| {
        view.update(cx, |window, cx| {
            window.config.sidebar_style.activity_bar = false;
            cx.notify();
        })
    });
    draw(cx);
    click_mark(cx);
    assert_eq!(cx.opened_url(), Some(format!("{}/checks", url(102))));
}

#[gpui::test]
fn one_with_no_checks_has_no_mark(cx: &mut TestAppContext) {
    let (view, cx, _guards) = one(cx);
    list(&view, Some(PrStatus::default()), cx);
    assert_eq!(rows(cx), 1);
    assert!(cx.debug_bounds(MARK).is_none());
}

#[gpui::test]
fn changed_checks_redraw_the_cached_sidebar(cx: &mut TestAppContext) {
    let (view, cx, _guards) = one(cx);
    let failed = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| listed(view.read(cx), cx).0[0].checks)
            .map(|checks| (checks.failed, checks.total))
    };
    follow(cx);
    draw(cx);
    let sidebar = view.read_with(cx, |view, _| view.sidebar_view.clone());
    let before = cx.update(|_, cx| sidebar.read(cx).renders);
    assert_eq!(failed(cx), Some((1, 3)));
    // Only the checks differ: the title, the state and the tone stay.
    let mut read = crate::pull_request::ci_fixture().unwrap();
    read.number = 102;
    read.url = url(102);
    read.title = "Change 102".into();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.finish_read(Reader::Sidebar, Key::new(&url(102), "mona"), Some(read));
            view.follow_pull_requests(cx);
        });
        window.draw(cx).clear(cx);
    });
    assert_eq!(failed(cx), Some((2, 6)));
    let after = cx.update(|_, cx| sidebar.read(cx).renders);
    assert!(after > before, "the cached sidebar was not redrawn");
}
