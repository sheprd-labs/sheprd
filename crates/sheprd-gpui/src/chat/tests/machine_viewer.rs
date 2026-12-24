//! The virtual machine viewer draws in the conversation, under the call that
//! used the machine, and stays on one machine while an agent drives several.

use super::{
    overlay::{attach_with, open, poll},
    *,
};
use crate::{
    chat::view::{machine_shown_for_test, show_machine_frame_for_test},
    machine::live::{self, ActionKind},
};
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use sheprd_chat_protocol::{Tool, ToolKind, ToolStatus};
use sheprd_client::ConnectTarget;
use std::io::Cursor as IoCursor;

fn call(id: u64, title: &str) -> Entry {
    Entry {
        id: EntryId(id),
        kind: EntryKind::Tool(Tool {
            call_id: format!("call-{id}"),
            content: Vec::new(),
            kind: ToolKind::Execute,
            locations: Vec::new(),
            parent: None,
            started_ms: None,
            status: ToolStatus::Completed,
            title: title.to_owned(),
        }),
    }
}

/// The agent acts on a machine borrowed from another computer, which needs no
/// virtual machine to run here.
fn act(name: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        live::note_action(
            Some("w1:p1".into()),
            name.to_owned(),
            Some(("studio".into(), "Studio".into())),
            ActionKind::Exec,
            "Running sh".into(),
            cx,
        );
    });
}

fn shown(view: &gpui::Entity<crate::SheprdWindow>, cx: &mut VisualTestContext) -> Option<String> {
    view.update(cx, |_, cx| machine_shown_for_test("w1:p1", cx))
}

#[gpui::test]
fn the_viewer_sits_in_the_conversation_and_stays_on_one_machine(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let entries = vec![
        agent(1, "Preparing both machines."),
        call(2, "prepare.py one two"),
    ];
    let _stream = attach_with(&view, &program, snapshot(cursor(1, 0), entries), cx);
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-vm-panel").is_none());

    act("one", cx);
    poll(&view, &program, cx);
    poll(&view, &program, cx);
    let panel = cx.debug_bounds("chat-vm-panel").unwrap();
    let row = view
        .read_with(cx, |view, _| {
            let list = &view.chats.pane("w1:p1").unwrap().list;
            list.bounds_for_item(1)
        })
        .unwrap();
    assert!(
        panel.top() >= row.top() && panel.bottom() <= row.bottom(),
        "{panel:?} is not in the call's row {row:?}"
    );
    assert!(cx.debug_bounds("chat-vm-sw-two").is_none());

    for _ in 0..3 {
        for name in ["two", "one"] {
            act(name, cx);
            poll(&view, &program, cx);
            assert_eq!(shown(&view, cx).as_deref(), Some("one"));
        }
    }

    // The other machine is one click away, and then stays.
    poll(&view, &program, cx);
    let two = cx.debug_bounds("chat-vm-sw-two").unwrap();
    cx.simulate_click(two.center(), Modifiers::none());
    poll(&view, &program, cx);
    assert_eq!(shown(&view, cx).as_deref(), Some("two"));
    act("one", cx);
    poll(&view, &program, cx);
    assert_eq!(shown(&view, cx).as_deref(), Some("two"));

    // Closed by the person, it stays closed while the agent works on.
    let close = cx.debug_bounds("chat-vm-close").unwrap();
    cx.simulate_click(close.center(), Modifiers::none());
    act("two", cx);
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-vm-panel").is_none());

    // Also once the chat turns to another machine, and back.
    for name in ["one", "two"] {
        cx.update(|_, cx| live::pick_machine("w1:p1", name, Some("studio"), cx));
        act(name, cx);
        poll(&view, &program, cx);
        poll(&view, &program, cx);
        assert_eq!(shown(&view, cx), None);
        assert!(cx.debug_bounds("chat-vm-panel").is_none());
    }

    // The pill opens it again.
    let pill = cx.debug_bounds("chat-vm-toggle").unwrap();
    cx.simulate_click(pill.center(), Modifiers::none());
    poll(&view, &program, cx);
    assert_eq!(shown(&view, cx).as_deref(), Some("two"));
}

/// Expanded, the screen grows past the reading width to what the pane holds,
/// and its frame fills it, without bands above and below, as when compact.
#[gpui::test]
fn the_expanded_screen_keeps_its_shape(cx: &mut TestAppContext) {
    const READING: u16 = 400;
    const FRAME: (u32, u32) = (320, 180);
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let entries = vec![call(1, "prepare.py one")];
    let _stream = attach_with(&view, &program, snapshot(cursor(1, 0), entries), cx);
    view.update(cx, |view, _| view.config.chat.max_width = READING);
    act("one", cx);
    poll(&view, &program, cx);
    poll(&view, &program, cx);
    let mut png = IoCursor::new(Vec::new());
    image::RgbaImage::new(FRAME.0, FRAME.1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    cx.update(|_, cx| show_machine_frame_for_test("w1:p1", png.get_ref(), FRAME, cx));
    view.update(cx, |_, cx| cx.notify());

    // The frame covers the screen inside its border, give or take a pixel
    // of rounding, in the frame's shape.
    let filled = |cx: &mut VisualTestContext| {
        poll(&view, &program, cx);
        let screen = cx.debug_bounds("chat-vm-screen").unwrap();
        let frame = cx.debug_bounds("live-screen-frame").unwrap();
        let border = screen.size.width - frame.size.width;
        assert!(
            border >= gpui::px(0.) && border <= gpui::px(4.),
            "{frame:?}"
        );
        assert!(
            (screen.size.height - frame.size.height - border).abs() <= gpui::px(1.),
            "{frame:?} in {screen:?}"
        );
        let shape = screen.size.width / screen.size.height;
        assert!(
            (shape - FRAME.0 as f32 / FRAME.1 as f32).abs() < 0.01,
            "{screen:?}"
        );
        screen
    };
    let toggle = |cx: &mut VisualTestContext| {
        let button = cx.debug_bounds("chat-vm-size").unwrap();
        cx.simulate_click(button.center(), Modifiers::none());
    };
    let compact = filled(cx);
    assert_eq!(compact.size.width, gpui::px(f32::from(READING)));

    toggle(cx);
    let wide = filled(cx);
    assert!(wide.size.width > compact.size.width, "{wide:?}");
    // Narrower than its full width, so the height came down with it.
    assert!(wide.size.height < gpui::px(600.), "{wide:?}");

    toggle(cx);
    assert_eq!(filled(cx).size, compact.size);
}

/// A ruler of turns is drawn over the conversation's left edge, where an
/// expanded screen must not lie under it and lose its clicks.
#[gpui::test]
fn the_expanded_screen_leaves_the_turn_ruler_its_gutter(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let prompt = Entry {
        id: EntryId(1),
        kind: EntryKind::User {
            guest: None,
            text: "Prepare it".into(),
            files: 0,
            note: None,
        },
    };
    let entries = vec![prompt, call(2, "prepare.py one")];
    let _stream = attach_with(&view, &program, snapshot(cursor(1, 0), entries), cx);
    view.update(cx, |view, _| {
        view.hosted = true;
        view.config.features.moonframe_tools = true;
        view.config.chat.max_width = 400;
    });
    act("one", cx);
    let ruler = |cx: &mut VisualTestContext| {
        poll(&view, &program, cx);
        poll(&view, &program, cx);
        let turns = view.read_with(cx, |view, _| view.hosted_chat_turns());
        let right = turns["left"].as_f64().unwrap() + turns["width"].as_f64().unwrap();
        let screen = cx.debug_bounds("chat-vm-screen").unwrap();
        assert!(
            f64::from(screen.left()) >= right,
            "{screen:?} under {right}"
        );
        (turns["width"].as_f64().unwrap(), screen.size.width)
    };
    let compact = ruler(cx);
    let button = cx.debug_bounds("chat-vm-size").unwrap();
    cx.simulate_click(button.center(), Modifiers::none());
    let wide = ruler(cx);
    assert!(wide.0 < compact.0, "{wide:?} from {compact:?}");
    assert!(wide.1 > compact.1, "{wide:?} from {compact:?}");
}
