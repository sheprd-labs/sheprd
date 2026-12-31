//! The text of a row: the repository's name and number keep their width, and
//! the title takes what is left, cut with an ellipsis. A name longer than the
//! row is cut too, never the number or the check mark.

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
    for text in ["app", " #102"] {
        assert_eq!(shown(text, cx), text, "never cut");
    }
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
        view.finish_read(Reader::Sidebar, Key::new(&url(102), "mona"), Some(read));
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
    assert!(probes.contains_key("app") && probes.contains_key(" #7"));
    assert!(!probes.keys().any(|text| text.contains(REPO)));
}

#[gpui::test]
fn a_long_repository_name_is_cut_before_the_number_and_the_mark(cx: &mut TestAppContext) {
    let style = LayoutMode::new(Density::Normal, Style::Flat);
    // The longest name the chat protocol takes.
    let name = "long-name-".repeat(10);
    let long = PullRequest::new(&format!("acme/{name}"), 102, Vec::new()).unwrap();
    let mut read = read_pull(102, TITLE, State::Open);
    read.url = long.url.clone();
    let listing = vec![(target("p10"), vec![long.clone()])];
    let (view, cx, _guards) = open_unread(cx, style, (1200., 900.), listing, true);
    view.update(cx, |view, cx| {
        view.finish_read(Reader::Sidebar, Key::new(&long.url, "mona"), Some(read));
        view.sidebar_width = Some(crate::sidebar::metrics::SIDEBAR_LEAST);
        cx.notify();
    });
    draw(cx);
    let [sidebar, row, number, title, mark] = [
        "sidebar",
        "pull-request-0",
        "pull-request-0-number",
        "pull-request-0-title",
        "pull-request-checks-0",
    ]
    .map(|key| cx.debug_bounds(key).unwrap());
    assert!(sidebar.size.width <= px(crate::sidebar::metrics::SIDEBAR_LEAST));
    assert!(row.left() >= sidebar.left() && row.right() <= sidebar.right());
    assert!(number.left() > row.left() && number.right() <= mark.left());
    assert!(mark.right() <= row.right(), "{mark:?} in {row:?}");
    assert_eq!(title.size.width, px(0.), "the title gave way first");
    let probes = cx.update(|_, cx| cx.global::<TextProbes>().0.clone());
    assert!(probes[&name].1.ends_with('…'), "{}", probes[&name].1);
    assert_eq!(probes[" #102"].1, " #102");
    cx.simulate_click(mark.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.opened_url(), Some(format!("{}/checks", long.url)));
}
