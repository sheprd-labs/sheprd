//! A row's text and check mark, which are those of the sidebar's section.

use super::*;
use crate::{
    SheprdWindow, chat::rail_pulls::Key, pull_request::State, sidebar::layout_tests::TextProbes,
};
use gpui::{Entity, VisualTestContext, px};
use sheprd_github::pull_request::PullRequest as Read;

const OTHER: &str = "https://github.com/other/herdr-gpui/pull/7";
const TITLE: &str = "Let a chat's right pane show the whole title of a pull request \
                     when the person makes it wide enough to hold every word";
const ROW: &str = "chat-rail-pull-request-0";
const MARK: &str = "chat-rail-pull-request-checks-0";

/// A chat that names `urls`, the newest last.
pub(super) fn chat(
    view: &Entity<SheprdWindow>,
    program: &Program,
    urls: &[&str],
    cx: &mut VisualTestContext,
) -> impl Sized + use<> {
    let ServerMessage::Snapshot {
        cursor,
        mut transcript,
    } = idle(vec![agent(1, "Opened it.")])
    else {
        unreachable!("idle is a snapshot");
    };
    transcript.pull_requests = urls
        .iter()
        .map(|url| PullRequest::parse(url).unwrap())
        .collect();
    let snapshot = ServerMessage::Snapshot { cursor, transcript };
    attach_with(view, program, snapshot, cx)
}

/// Ends a read of `URL` that found `read`.
fn found(
    view: &Entity<SheprdWindow>,
    program: &Program,
    mut read: Read,
    cx: &mut VisualTestContext,
) {
    read.url = URL.into();
    read.number = 1446;
    read.title = TITLE.into();
    view.update(cx, |view, cx| {
        view.finish_rail_read(Key::new(URL, "mona"), Some(read));
        cx.notify();
    });
    poll(view, program, cx);
}

fn shown(text: &str, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| {
        let probes = cx.global::<TextProbes>();
        probes.0.get(text).map(|probe| probe.1.clone())
    })
}

#[gpui::test]
fn a_row_has_the_check_mark_only_while_its_checks_are_known(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = chat(&view, &program, &[URL], cx);
    assert!(cx.debug_bounds(ROW).is_some());
    assert!(cx.debug_bounds(MARK).is_none(), "nothing read them yet");

    found(&view, &program, crate::pull_request::fixture().unwrap(), cx);
    let mark = cx.debug_bounds(MARK).expect("the failing checks");
    let row = cx.debug_bounds(ROW).unwrap();
    assert!(mark.left() > row.center().x && mark.right() <= row.right());
    // Its own click: the checks, while the row opens the page.
    cx.simulate_click(mark.center(), Modifiers::default());
    poll(&view, &program, cx);
    assert_eq!(cx.opened_url(), Some(format!("{URL}/checks")));

    // A merged one keeps its mark.
    let mut merged = crate::pull_request::green_fixture().unwrap();
    merged.state = State::Merged;
    found(&view, &program, merged, cx);
    assert!(cx.debug_bounds(MARK).is_some(), "the passed checks");
}

#[gpui::test]
fn a_row_names_the_repository_without_its_owner(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = chat(&view, &program, &[OTHER, URL], cx);
    for text in ["herdr-gpui", " #1446", " #7"] {
        assert_eq!(shown(text, cx).as_deref(), Some(text));
    }
    // The owner, which tells the two apart, is in the row's label.
    let rows = view.read_with(cx, |view, cx| {
        let chat = view.chats.pane("w1:p1").unwrap();
        view.pull_request_list(chat, cx).rows
    });
    assert_eq!(rows[0].full(), "sheprd-labs/herdr-gpui #1446");
    assert_eq!(rows[1].full(), "other/herdr-gpui #7");
}

#[gpui::test]
fn a_wider_pane_shows_more_of_the_title(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = chat(&view, &program, &[URL], cx);
    found(&view, &program, crate::pull_request::fixture().unwrap(), cx);
    let mut at = |width: f32| {
        view.update(cx, |view, cx| {
            view.chat_rail_width.restore(Some(width));
            cx.notify();
        });
        poll(&view, &program, cx);
        assert_eq!(
            cx.debug_bounds("chat-rail").unwrap().size.width,
            px(width),
            "the pane took the width"
        );
        let title = shown(TITLE, cx).expect("the title");
        let reference = cx.debug_bounds("chat-rail-pull-request-0-reference");
        let mark = cx.debug_bounds(MARK).unwrap();
        assert!(mark.right() <= cx.debug_bounds(ROW).unwrap().right());
        (title, reference.unwrap().size, mark.size)
    };
    let (narrow, narrow_reference, narrow_mark) = at(240.);
    let (wide, wide_reference, wide_mark) = at(330.);
    for title in [&narrow, &wide] {
        assert!(title.ends_with('…'), "{title}");
    }
    assert!(
        wide.chars().count() > narrow.chars().count() + 5,
        "{narrow} / {wide}"
    );
    assert_eq!((narrow_reference, narrow_mark), (wide_reference, wide_mark));
}

#[gpui::test]
fn a_long_repository_name_keeps_the_number_and_the_mark_in_the_narrowest_pane(
    cx: &mut TestAppContext,
) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let name = "long-name-".repeat(10);
    let long = format!("https://github.com/acme/{name}/pull/1446");
    let _stream = chat(&view, &program, &[&long], cx);
    let mut read = crate::pull_request::fixture().unwrap();
    read.url = long.clone();
    read.number = 1446;
    read.title = TITLE.into();
    view.update(cx, |view, cx| {
        view.finish_rail_read(Key::new(&long, "mona"), Some(read));
        // Brought up to the least width the pane takes.
        view.chat_rail_width.restore(Some(1.));
        cx.notify();
    });
    poll(&view, &program, cx);
    let least = view.read_with(cx, |view, _| view.chat_rail_width.chosen().unwrap());
    let [rail, row, number, mark] = ["chat-rail", ROW, "chat-rail-pull-request-0-number", MARK]
        .map(|key| cx.debug_bounds(key).unwrap());
    assert_eq!(rail.size.width, px(least));
    assert!(row.left() >= rail.left() && row.right() <= rail.right());
    assert!(number.left() > row.left() && number.right() <= mark.left());
    assert!(mark.right() <= row.right(), "{mark:?} in {row:?}");
    assert!(shown(&name, cx).unwrap().ends_with('…'));
    cx.simulate_click(mark.center(), Modifiers::default());
    poll(&view, &program, cx);
    assert_eq!(cx.opened_url(), Some(format!("{long}/checks")));
}
