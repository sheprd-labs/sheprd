//! A `ui` request that waits for the windows still opening.
use super::*;
use crate::control::protocol::Request;
use gpui::AppContext;

/// Asks for guidance while a window opens, does `meanwhile` with the caller's
/// end, and returns what it still holds and the guidance then shown.
fn guided<T>(
    meanwhile: impl FnOnce(crate::control::server::socket::Answer) -> T,
    cx: &mut gpui::TestAppContext,
) -> (T, String) {
    let main = cx.add_window(crate::sidebar::layout_tests::fixture_window);
    let call = call(UiOp::Guide {
        text: Some("Look here".into()),
        highlight: None,
    });
    let (incoming, answer) =
        crate::control::server::socket::Incoming::relayed(Request::Ui(call.clone()));
    let held = cx.update(|cx| {
        crate::opening::window(
            gpui::WindowOptions::default(),
            |_, cx| cx.new(|_| gpui::Empty),
            |_, _| {},
            cx,
        );
        serve_ui(call, incoming, cx);
        assert!(answer.poll().is_none(), "it waits for the window");
        meanwhile(answer)
    });
    cx.run_until_parked();
    let shown = main
        .update(cx, |view, _, cx| view.agent_guidance.read(cx).text.clone())
        .unwrap();
    (held, shown)
}

#[gpui::test]
fn a_request_that_waited_takes_effect(cx: &mut gpui::TestAppContext) {
    let (answer, shown) = guided(|answer| answer, cx);
    assert!(matches!(answer.poll(), Some(Response::Done { .. })));
    assert_eq!(shown, "Look here");
}

#[gpui::test]
fn a_request_whose_caller_gave_up_meanwhile_changes_nothing(cx: &mut gpui::TestAppContext) {
    let ((), shown) = guided(drop, cx);
    assert_eq!(shown, "");
}
