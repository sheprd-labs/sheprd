//! The text of a row: the repository's name and number keep their width, and
//! the title takes what is left, cut with an ellipsis.

use super::*;
use crate::sidebar::layout_tests::TextProbes;

const TITLE: &str = "Add rate limiting to the login endpoint, per address and per account, \
                     with a clear answer for a client that tries too often";

/// What the title and the reference show, and where each and the check mark
/// lie, in a sidebar of `width`.
fn at(
    view: &Entity<SheprdWindow>,
    width: f32,
    cx: &mut VisualTestContext,
) -> (String, [Bounds<Pixels>; 4]) {
    view.update(cx, |view, cx| {
        view.sidebar_width = Some(width);
        cx.notify();
    });
    draw(cx);
    let shown = |text: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<TextProbes>().0[text].1.clone())
    };
    assert_eq!(shown("app #102", cx), "app #102", "never cut");
    let bounds = [
        "pull-request-0",
        "pull-request-0-reference",
        "pull-request-0-title",
        "pull-request-checks-0",
    ]
    .map(|key| cx.debug_bounds(key).unwrap());
    (shown(TITLE, cx), bounds)
}

#[gpui::test]
fn the_title_takes_the_width_left_and_nothing_else_shrinks(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let (view, cx, _guards) = open(cx, style, (1200., 900.), vec![102], Vec::new());
    let read = read_pull(102, TITLE, State::Open);
    view.update(cx, |view, _| {
        view.finish_read(Reader::Sidebar, &url(102), Some(read));
    });
    let (narrow, narrow_at) = at(&view, 240., cx);
    let (wide, wide_at) = at(&view, 400., cx);
    for title in [&narrow, &wide] {
        assert!(title.ends_with('…'), "{title}");
        assert!(TITLE.starts_with(title.trim_end_matches('…')), "{title}");
    }
    assert!(
        wide.chars().count() > narrow.chars().count() + 5,
        "a wider sidebar shows more: {narrow} / {wide}"
    );
    for [row, reference, title, mark] in [narrow_at, wide_at] {
        assert!(row.left() < reference.left());
        assert!(reference.right() <= title.left() && title.right() <= mark.left());
        assert!(mark.right() <= row.right(), "the mark stays in the row");
        assert_eq!(row.size.height, narrow_at[0].size.height, "one line");
    }
    assert_eq!(narrow_at[1].size, wide_at[1].size, "the name and number");
    assert_eq!(narrow_at[3].size, wide_at[3].size, "the mark");
    assert!(wide_at[2].size.width > narrow_at[2].size.width + px(100.));
}

#[gpui::test]
fn one_with_no_title_shows_the_name_and_number_alone(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    let listing = vec![(target("p10"), vec![pull(7)])];
    let (_view, cx, _guards) = open_unread(cx, style, (1200., 900.), listing, true);
    let probes = cx.update(|_, cx| cx.global::<TextProbes>().0.clone());
    assert!(probes.contains_key("app #7"));
    assert!(!probes.keys().any(|text| text.contains(REPO)));
}
