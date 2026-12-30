//! The sidebar's section and the right pane show one chat's pull requests as
//! one list: the same rows, in the same order.

use super::{rows::chat, *};
use crate::{
    SheprdWindow,
    chat::{pr_descriptions::Descriptions, rail_pulls::Key},
    github::Auth,
    pull_request::State,
    sidebar::layout_tests::TextProbes,
};
use gpui::{Entity, Pixels, VisualTestContext};

const OWN: &str = "https://github.com/sheprd-labs/herdr-gpui/pull/1400";
const URLS: [&str; 5] = [
    // Neither by repository, nor by number, nor by state.
    "https://github.com/acme/sheprd/pull/2232",
    "https://github.com/pawio-com/RagAI/pull/25",
    OWN,
    "https://github.com/acme/sheprd/pull/2819",
    "https://github.com/acme/sheprd/pull/2025",
];
const RAIL: &str = "chat-rail-pull-request";
const SIDEBAR: &str = "pull-request";

/// What `place` draws from top to bottom, and in each row from left to
/// right: the parts' keys, without the place's own prefix.
fn drawn(place: &str, cx: &mut VisualTestContext) -> Vec<String> {
    let mut at = |name: &str| {
        let key: &'static str = Box::leak(format!("{place}-{name}").into_boxed_str());
        cx.debug_bounds(key)
    };
    let mut lines: Vec<(Pixels, Vec<String>)> = ["mentioned", "more", "sign-in"]
        .iter()
        .filter_map(|name| Some((at(name)?.top(), vec![(*name).to_owned()])))
        .collect();
    for index in 0..8 {
        let Some(row) = at(&index.to_string()) else {
            break;
        };
        let mut parts: Vec<(Pixels, String)> = [
            format!("checks-{index}"),
            format!("{index}-title"),
            format!("{index}-reference"),
        ]
        .into_iter()
        .filter_map(|name| Some((at(&name)?.left(), name)))
        .collect();
        parts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        lines.push((row.top(), parts.into_iter().map(|part| part.1).collect()));
    }
    lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    lines.into_iter().flat_map(|line| line.1).collect()
}

/// Draws both places afresh and checks that they show one list, which it
/// gives with its rows' text.
fn same(
    view: &Entity<SheprdWindow>,
    program: &Program,
    cx: &mut VisualTestContext,
) -> crate::pull_request::list::List {
    view.update(cx, |view, cx| {
        view.follow_pull_requests(cx);
        cx.notify();
    });
    poll(view, program, cx);
    let (left, right) = view.read_with(cx, |view, cx| {
        let chat = view.chats.pane("w1:p1").unwrap();
        (
            view.front_pull_request_list(cx).expect("the section"),
            view.pull_request_list(chat, cx),
        )
    });
    assert_eq!(left, right);
    let (left_drawn, right_drawn) = (drawn(SIDEBAR, cx), drawn(RAIL, cx));
    assert!(
        right_drawn.contains(&"0-title".to_owned()),
        "{right_drawn:?}"
    );
    assert_eq!(left_drawn, right_drawn);
    left
}

#[gpui::test]
fn both_places_draw_the_same_rows_in_the_same_order(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    cx.simulate_resize(gpui::size(gpui::px(1800.), gpui::px(1400.)));
    view.update(cx, |view, _| {
        let snapshot = Arc::make_mut(view.live.snapshot.as_mut().unwrap());
        let tree = snapshot.workspaces[0].worktree.as_mut().unwrap();
        tree.key = crate::sidebar::layout_tests::REPO_KEY.into();
    });
    let program = Program::new();
    let _stream = chat(&view, &program, &URLS, cx);
    let numbers = |list: &crate::pull_request::list::List| {
        let rows = list.rows.iter();
        rows.map(|row| row.number).collect::<Vec<_>>()
    };

    // Nothing is known yet: the chat's order, the newest first.
    let list = same(&view, &program, cx);
    assert_eq!(numbers(&list), [2025, 2819, 1400, 25, 2232]);

    // Reads that found one merged and one failing change no place's order.
    view.update(cx, |view, _| {
        for (url, number, state) in [(URLS[4], 2025, State::Merged), (URLS[1], 25, State::Open)] {
            let mut read = crate::pull_request::fixture().unwrap();
            read.url = url.into();
            read.number = number;
            read.title = format!("Change {number}");
            read.state = state;
            view.finish_rail_read(Key::new(url, "mona"), Some(read));
        }
    });
    let list = same(&view, &program, cx);
    assert_eq!(numbers(&list), [2025, 2819, 1400, 25, 2232]);
    assert!(list.rows[0].checks.is_some() && list.rows[3].checks.is_some());
    assert_ne!(list.rows[0].tone, list.rows[3].tone);
    cx.update(|_, cx| {
        let probes = &cx.global::<TextProbes>().0;
        assert!(probes.contains_key(" #25") && probes.contains_key("Change 25"));
    });

    // The branch's own leads in both.
    view.update(cx, |view, _| {
        let mut pr = crate::pull_request::fixture().unwrap();
        pr.url = OWN.into();
        pr.number = 1400;
        view.seed_chat_own_pull_request("w1:p1", pr);
    });
    let list = same(&view, &program, cx);
    assert!(list.own);
    assert_eq!(numbers(&list), [1400, 2025, 2819, 25, 2232]);

    // Signed out, both say so, one time, under the rows.
    view.update(cx, |view, _| view.menu.github = Auth::no_account_fixture());
    let list = same(&view, &program, cx);
    assert!(list.signed_out && list.rows.iter().all(|row| row.title.is_none()));
    assert_eq!(drawn(RAIL, cx).last().map(String::as_str), Some("sign-in"));
}

#[gpui::test]
fn a_row_opens_the_description_only_from_the_right_pane(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    cx.simulate_resize(gpui::size(gpui::px(1800.), gpui::px(1400.)));
    let program = Program::new();
    let _stream = chat(&view, &program, &[URL], cx);
    cx.update(|_, cx| Descriptions::seed(URL, "What it does.", cx));
    same(&view, &program, cx);
    // Whether a click on `name` opened the description here, or else its page.
    let click = |name: &'static str, held: Modifiers, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(name).unwrap_or_else(|| panic!("{name}"));
        cx.update(|_, cx| cx.open_url("about:blank"));
        cx.simulate_click(at.center(), held);
        let here = view.read_with(cx, |view, _| view.chat_viewer_open("w1:p1"));
        assert_eq!(cx.opened_url().as_deref() != Some(URL), here, "{name}");
        here
    };
    let plain = Modifiers::default();
    assert!(!click("pull-request-0-title", plain, cx));
    assert!(!click("pull-request-page-0", plain, cx));
    assert!(!click("chat-rail-pull-request-page-0", plain, cx));
    let held = cx.update(|_, cx| Modifiers::secondary_key(cx));
    assert!(!click("chat-rail-pull-request-0-title", held, cx));
    assert!(click("chat-rail-pull-request-0-title", plain, cx));
}
