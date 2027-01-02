//! The squares in a host's window, where a plugin draws them.
use super::*;
use crate::{embed::Host, overview::AgentsAction, window::host_regions::Region};
use gpui::{AnyView, Context, IntoElement, Render, Window, div, prelude::*};

/// A host's window: the bar, and the plugin's question while it is on.
struct Shell {
    bar: AnyView,
    body: AnyView,
    question: Option<AnyView>,
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.body.clone()))
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .children(
                        self.question
                            .clone()
                            .map(|question| div().w(px(700.)).min_w_0().h_full().child(question)),
                    )
                    .child(div().flex_1().h_full().child(self.bar.clone())),
            )
    }
}

fn act(view: &Entity<SheprdWindow>, action: AgentsAction, cx: &mut VisualTestContext) {
    view.update_in(cx, |view, window, cx| {
        view.hosted_squares_action(action, window, cx);
    });
}

fn hosted(cx: &mut TestAppContext, plugin: bool) -> (Entity<SheprdWindow>, &mut VisualTestContext) {
    let (view, cx) = asking(cx);
    view.update(cx, |view, _| view.hosted = true);
    let host = Host::for_test(view.clone());
    cx.update(|window, cx| {
        window.replace_root(cx, |_, cx| Shell {
            bar: host.region(Region::StatusBar, cx),
            body: host.main(),
            question: plugin.then(|| host.region(Region::AgentQuestion, cx)),
        });
    });
    for _ in 0..3 {
        draw(cx);
    }
    (view, cx)
}

#[gpui::test]
fn the_window_keeps_the_question_and_its_answers(cx: &mut TestAppContext) {
    let (view, cx) = hosted(cx, true);
    let read = view.read_with(cx, |view, _| view.hosted_squares());
    assert_eq!(read["shown"], true);
    assert_eq!(read["line"]["kind"], "asks");
    assert!(read["line"]["room"].as_f64().unwrap() >= 260.);
    // The plugin hears that one asks, never what, nor what may be answered.
    let request = permission(4);
    let text = read.to_string();
    assert!(!text.contains(&request.title), "{text}");
    for option in &request.options {
        assert!(!text.contains(&option.name), "{} in {text}", option.name);
    }
    // The bar leaves the squares to it, and the question is answered here.
    assert!(bounds(cx, "agent-squares").is_none());
    click(cx, "squares-answer-0");
    assert_eq!(sent(&view, cx, "p0").len(), 1);
    // The answer on its way keeps room for its words and Undo.
    let (given, room) = view.read_with(cx, |view, _| {
        let given = matches!(
            view.overview.squares.line,
            Line::Needs { given: Some(_), .. }
        );
        (given, view.squares_question_room(px(1300.)))
    });
    assert!(given);
    assert!(room >= px(500.), "{room:?}");
}

#[gpui::test]
fn the_plugins_list_opens_steps_and_closes(cx: &mut TestAppContext) {
    let (view, cx) = hosted(cx, true);
    let stamp = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.squares_stamp());
    let before = stamp(cx);
    act(&view, AgentsAction::List(true), cx);
    // The layout is told at once, not on its next look.
    assert_ne!(stamp(cx), before);
    let read = view.read_with(cx, |view, _| view.hosted_squares());
    assert_eq!(read["open"], true);
    let row = &read["list"]["rows"][0];
    assert_eq!(row["phase"], "needs");
    let cells = row["cells"].as_array().unwrap();
    let shades = read["list"]["shades"].as_array().unwrap().len() as u64;
    assert_eq!(cells.len(), 24);
    assert!(
        cells
            .iter()
            .all(|cell| (1..=shades).contains(&cell.as_u64().unwrap()))
    );
    // An agent gone since is ignored.
    act(&view, AgentsAction::Open("gone".into()), cx);
    assert!(view.read_with(cx, |view, _| view.overview.squares.open));
    let key = row["key"].as_str().unwrap().to_owned();
    act(&view, AgentsAction::Open(key), cx);
    assert!(!view.read_with(cx, |view, _| view.overview.squares.open));
}

#[gpui::test]
fn turned_off_the_plugin_takes_the_squares_with_it(cx: &mut TestAppContext) {
    let (view, cx) = hosted(cx, false);
    assert!(bounds(cx, "agent-squares").is_none());
    assert!(bounds(cx, "squares-answer-0").is_none());
    assert!(!view.update(cx, |view, cx| view.open_squares(cx)));
}

/// Beside the squares and the question the bar keeps its own items' button,
/// and the layout hears of a width that changed by itself.
#[gpui::test]
fn the_question_leaves_the_bar_its_shelf(cx: &mut TestAppContext) {
    let (view, cx) = hosted(cx, true);
    let room = |cx: &mut VisualTestContext, width: f32| {
        view.update(cx, |view, _| {
            view.viewport_width = width;
            let bar = f32::from(view.hosted_bar());
            let read = view.hosted_squares();
            (
                bar,
                read["line"]["room"].as_f64().unwrap() as f32,
                view.squares_stamp(),
            )
        })
    };
    let (_, wide, before) = room(cx, 1600.);
    let (bar, narrow, after) = room(cx, 640.);
    assert!(bar < 640., "the sidebar is not the bar's: {bar}");
    assert!(narrow < wide && narrow <= bar - 110., "{narrow} of {bar}");
    assert_ne!(before, after);
    // What the plugin draws itself is told the same limit.
    let read = view.read_with(cx, |view, _| view.hosted_squares());
    assert!(read["room"].as_f64().unwrap() as f32 <= bar - 110.);
}

/// However long the agent's name and the answer are, Undo can be pressed.
#[gpui::test]
fn undo_stays_in_the_bar_beside_a_long_answer(cx: &mut TestAppContext) {
    let (view, cx) = hosted(cx, true);
    click(cx, "squares-answer-0");
    view.update(cx, |view, cx| {
        let Line::Needs {
            title,
            waiting,
            given: Some(given),
            ..
        } = &mut view.overview.squares.line
        else {
            panic!("the answer is not on its way");
        };
        given.held = true;
        *title = "an agent with a long name ".repeat(4);
        *waiting = 3;
        given.label = "Yes, and allow it from now on ".repeat(8);
        cx.notify();
    });
    for width in [1600., 260.] {
        cx.simulate_resize(size(px(width), px(800.)));
        draw(cx);
        let line = bounds(cx, "squares-line").unwrap();
        let undo = bounds(cx, "squares-undo").unwrap();
        assert!(line.size.width <= px(width));
        assert!(undo.right() <= line.right(), "{undo:?} outside {line:?}");
    }
}

/// Moonframe takes 10,000 values from a provider, and nothing past that.
#[gpui::test]
fn a_big_fleet_still_reaches_the_layout(cx: &mut TestAppContext) {
    fn values(value: &serde_json::Value) -> usize {
        match value {
            serde_json::Value::Array(items) => 1 + items.iter().map(values).sum::<usize>(),
            serde_json::Value::Object(fields) => 1 + fields.values().map(values).sum::<usize>(),
            _ => 1,
        }
    }
    let (view, cx) = hosted(cx, true);
    act(&view, AgentsAction::List(true), cx);
    let read = view.update(cx, |view, _| {
        let squares = &mut view.overview.squares.squares;
        let asks = squares
            .iter()
            .find(|square| square.phase == Phase::Needs)
            .unwrap()
            .clone();
        squares.clear();
        squares.resize(900, asks);
        view.hosted_squares()
    });
    assert!(values(&read) < 10_000, "{}", values(&read));
    assert_eq!(read["list"]["rows"].as_array().unwrap().len(), 100);
    assert!(read["list"]["more"].as_str().unwrap().contains("800"));
    // Their counts still tell of every one.
    assert_eq!(read["folded"], true);
    assert_eq!(read["counts"][0]["count"], 900);
}

/// A page hides only where the plugin's list is, not everywhere.
#[cfg(target_os = "linux")]
#[gpui::test]
fn the_plugins_list_says_where_it_covers_pages(cx: &mut TestAppContext) {
    let _embedded = crate::browser::linux::set_embedded_for_test(true);
    let (view, cx) = hosted(cx, true);
    let cover = |cx: &mut VisualTestContext| {
        draw(cx);
        draw(cx);
        view.read_with(cx, |view, _| view.agents_cover())
    };
    assert_eq!(cover(cx), None);
    act(&view, AgentsAction::List(true), cx);
    let list = cover(cx).unwrap();
    let bar = view.read_with(cx, |view, _| view.hosted_bar());
    assert!(list.size.width > px(0.) && list.size.width <= bar.min(px(720.)));
    assert!(list.size.height > px(0.) && list.size.height <= px(480.));
    act(&view, AgentsAction::List(false), cx);
    assert_eq!(cover(cx), None);
}
