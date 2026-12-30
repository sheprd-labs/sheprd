//! The line under the rows while no GitHub account is signed in.

use super::*;
use crate::{github::Auth, menu::Page, sidebar::layout_tests::TextProbes};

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
fn the_line_keeps_to_one_line_in_the_narrowest_sidebar(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (1200., 900.), vec![101], Vec::new());
    let words = crate::i18n::fl!("chat-rail-pull-requests-sign-in");
    let mut at = |width: f32| {
        view.update(cx, |view, cx| {
            view.sidebar_width = Some(width);
            cx.notify();
        });
        sign(&view, Auth::no_account_fixture(), cx);
        draw(cx);
        let hint = cx.debug_bounds(HINT).unwrap();
        assert!(hint.right() <= cx.debug_bounds("sidebar").unwrap().right());
        let probes = cx.update(|_, cx| cx.global::<TextProbes>().0.clone());
        (hint.size.height, probes[&words].1.clone())
    };
    let (wide, whole) = at(600.);
    let (narrow, cut) = at(crate::sidebar::metrics::SIDEBAR_LEAST);
    assert_eq!(whole, words);
    assert!(cut.ends_with('…'), "{cut}");
    assert_eq!(narrow, wide, "one line");
}

#[gpui::test]
fn an_account_on_another_device_keeps_the_rows_and_shows_no_line(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (1000., 900.), vec![101], Vec::new());
    // Signed in on the other device only, while this one is selected.
    view.update(cx, |view, _| {
        let hosts = &mut view.menu.github_hosts;
        hosts.insert("ssh:test".into(), Auth::connected_fixture());
    });
    sign(&view, Auth::no_account_fixture(), cx);
    let titles = |cx: &mut VisualTestContext| {
        let (rows, _) = cx.update(|_, cx| listed(view.read(cx), cx));
        rows.into_iter().map(|row| row.title).collect::<Vec<_>>()
    };
    assert_eq!(titles(cx), [Some("Change 101".to_owned())]);
    assert!(cx.debug_bounds(HINT).is_none(), "the rows have their data");
    // Signed out there too, no account is left: the rows lose it.
    view.update(cx, |view, _| {
        let hosts = &mut view.menu.github_hosts;
        hosts.insert("ssh:test".into(), Auth::no_account_fixture());
    });
    sign(&view, Auth::no_account_fixture(), cx);
    assert_eq!(titles(cx), [None]);
    assert!(cx.debug_bounds(HINT).is_some());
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
