use super::*;
use crate::{
    keymap::{DaemonKeys, Keymap, PaneKeys, SequenceTable, resolve_sequences},
    menu::Page,
    sidebar::layout_tests::fixture_window,
    window::MockPeer,
    worktree_scripts::tests::connect,
};
use sheprd_client::protocol::ClientMessage as DaemonMessage;
use std::collections::BTreeMap;

/// Binds `[sequences.s]` with `run` in `view`'s own keymap.
fn bind(view: &mut SheprdWindow, run: &[&str]) {
    let mut table = SequenceTable::new();
    table.insert(
        "s".into(),
        toml::from_str(&format!("keys = \"cmd-alt-c\"\nrun = {run:?}")).unwrap(),
    );
    let sequences = resolve_sequences(&table).unwrap();
    view.config.keybindings = Keymap::with_sequences(
        &BTreeMap::new(),
        &PaneKeys::new(),
        &sequences,
        &DaemonKeys::default(),
    )
    .unwrap();
}

/// The text of the next pane input `peer` receives.
fn typed(peer: &mut MockPeer) -> String {
    loop {
        if let DaemonMessage::ClientShellPaneInput { events, .. } = peer.receive() {
            for event in events {
                if let ClientPaneInputEvent::TextCommit(text) = event {
                    return text;
                }
            }
        }
    }
}

#[gpui::test]
fn steps_run_in_order_one_per_settled_frame(cx: &mut gpui::TestAppContext) {
    let mut peer = MockPeer::advertising(&[]);
    let (view, cx) = cx.add_window_view(fixture_window);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            connect(view, &peer, cx);
            bind(view, &["text:first", "text:second\r"]);
            let step = Step::Text("x".into());
            assert!(view.step_target(&step, window, cx).is_some());
            // The first step runs at the press, for feedback at once.
            view.start_sequence(0, window, cx);
            assert_eq!(view.sequence.as_ref().map(|run| run.next), Some(1));
            // The next frame runs the next step.
            view.advance_sequence(window, cx);
            assert!(view.sequence.is_none(), "the last step ends the run");
        })
    });
    assert_eq!(typed(&mut peer), "first");
    assert_eq!(typed(&mut peer), "second\r");
}

#[gpui::test]
fn a_step_waits_for_the_window_then_stops_with_a_warning(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            // Not connected, so no pane takes input.
            bind(view, &["text:never"]);
            view.start_sequence(0, window, cx);
            assert_eq!(view.sequence.as_ref().map(|run| run.next), Some(0));
            view.advance_sequence(window, cx);
            assert!(view.sequence.is_some(), "it waits while time is left");

            // A dialog the person is answering keeps it waiting.
            view.menu.page = Some(Page::About);
            view.sequence.as_mut().unwrap().deadline = Instant::now();
            view.advance_sequence(window, cx);
            let run = view.sequence.as_ref().unwrap();
            assert!(run.deadline > Instant::now() + SETTLE / 2);

            view.menu.page = None;
            view.sequence.as_mut().unwrap().deadline = Instant::now();
            view.advance_sequence(window, cx);
            assert!(view.sequence.is_none());
            let (flash, _) = view.flash.as_ref().unwrap();
            assert_eq!(flash, &Flash::warning(flash.text.clone()));
            assert!(flash.text.contains("stopped before step"), "{}", flash.text);
        })
    });
}

#[gpui::test]
fn a_second_press_while_one_runs_is_refused(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            bind(view, &["text:a"]);
            view.start_sequence(0, window, cx);
            view.start_sequence(0, window, cx);
            let (flash, _) = view.flash.as_ref().unwrap();
            assert!(flash.text.contains("still running"), "{}", flash.text);
            assert_eq!(view.sequence.as_ref().map(|run| run.next), Some(0));
            // An index no keymap binds does nothing.
            view.sequence = None;
            view.start_sequence(7, window, cx);
            assert!(view.sequence.is_none());
        })
    });
}

#[gpui::test]
fn a_command_step_runs_without_herdr_1(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            // Not connected: a command does not wait on Herdr 1, but text
            // has no terminal to go to.
            let command = Step::Command(crate::controls::Command::ToggleZenMode);
            let target = view.step_target(&command, window, cx);
            assert!(matches!(target, Some(Target::Window)));
            let text = Step::Text("x".into());
            assert!(view.step_target(&text, window, cx).is_none());
        })
    });
}
