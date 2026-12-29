//! The line under the rows while no GitHub account is signed in.

use super::*;
use crate::{github::Auth, menu::Page};

const HINT: &str = "pull-request-sign-in";

fn sign(view: &Entity<SheprdWindow>, auth: Auth, cx: &mut VisualTestContext) {
    view.update(cx, |view, _| view.menu.github = auth);
    // The tick's follow step tells the cached sidebar; a plain frame draws.
    follow(cx);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui::test]
fn signed_out_one_line_under_the_rows_opens_the_github_menu(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (1000., 900.), vec![101, 102], Vec::new());
    // Not before the saved sign-in was looked for.
    assert!(cx.debug_bounds(HINT).is_none());
    sign(&view, Auth::no_account_fixture(), cx);
    let hint = cx.debug_bounds(HINT).unwrap();
    let last = cx.debug_bounds("pull-request-1").unwrap();
    assert!(hint.top() >= last.bottom(), "one line, under every row");
    // The rows stay, with nothing GitHub said before the sign-out.
    let (rows, total) = cx.update(|_, cx| listed(view.read(cx), cx));
    assert_eq!(total, 2);
    for row in rows {
        assert_eq!((row.title, row.tone, row.checks), (None, None, None));
    }

    cx.simulate_click(hint.center(), Modifiers::default());
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(view.menu.page, Some(Page::GitHub)));
        assert!(!view.menu.github.busy(), "the person starts the sign-in");
    });
}

#[gpui::test]
fn signed_in_there_is_no_line(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (1000., 900.), vec![101], Vec::new());
    sign(&view, Auth::no_account_fixture(), cx);
    assert!(cx.debug_bounds(HINT).is_some());
    sign(&view, Auth::connected_fixture(), cx);
    assert!(cx.debug_bounds(HINT).is_none());
}
