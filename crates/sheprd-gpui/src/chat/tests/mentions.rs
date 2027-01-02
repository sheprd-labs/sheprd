//! `@` in the composer: lists the files under the agent's folder and writes
//! the chosen one's path into the draft.

use super::{
    overlay::{attach_with, open, poll},
    *,
};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use sheprd_chat_protocol::SessionInfo;
use sheprd_client::ConnectTarget;

fn checkout(files: &[&str]) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let done = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(folder.path())
        .status()
        .unwrap();
    assert!(done.success());
    for file in files {
        let path = folder.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    folder
}

fn in_folder(folder: &std::path::Path) -> ServerMessage {
    let mut transcript = Transcript::new("Claude");
    transcript.status = Status::Idle;
    transcript.entries = vec![agent(1, "Ready.")];
    transcript.session = Some(SessionInfo {
        restored_entries: Default::default(),
        can_steer: false,
        continued: None,
        cwd: Some(folder.to_str().unwrap().into()),
        id: "s".into(),
        title: None,
    });
    ServerMessage::Snapshot {
        cursor: cursor(1, 0),
        transcript: Box::new(transcript),
    }
}

fn draft(view: &Entity<crate::SheprdWindow>, cx: &VisualTestContext) -> String {
    view.read_with(cx, |view, cx| {
        let pane = view.chats.pane("w1:p1").unwrap();
        pane.composer.as_ref().unwrap().read(cx).text().to_owned()
    })
}

fn type_and_list(
    text: &str,
    view: &Entity<crate::SheprdWindow>,
    program: &Program,
    cx: &mut VisualTestContext,
) {
    cx.simulate_input(text);
    cx.run_until_parked();
    poll(view, program, cx);
}

#[gpui::test]
fn enter_writes_the_chosen_file_and_keeps_the_draft(cx: &mut TestAppContext) {
    let folder = checkout(&["src/main.rs", "src/lib.rs", "README.md"]);
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, in_folder(folder.path()), cx);

    type_and_list("look at @main", &view, &program, cx);
    assert!(cx.debug_bounds("chat-file-0").is_some());
    assert!(cx.debug_bounds("chat-file-1").is_none());
    cx.simulate_keystrokes("enter");
    poll(&view, &program, cx);
    assert_eq!(draft(&view, cx), "look at @src/main.rs ");
    assert!(cx.debug_bounds("chat-files").is_none());
}

#[gpui::test]
fn arrows_tab_and_clicks_choose_in_a_draft_of_several_lines(cx: &mut TestAppContext) {
    let folder = checkout(&["src/main.rs", "README.md"]);
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, in_folder(folder.path()), cx);

    cx.simulate_input("first");
    cx.simulate_keystrokes("shift-enter");
    // The top of the folder: README.md, then src/.
    type_and_list("@", &view, &program, cx);
    cx.simulate_keystrokes("down tab");
    cx.run_until_parked();
    poll(&view, &program, cx);
    assert_eq!(draft(&view, cx), "first\n@src/");
    // The folder itself, then what is in it.
    let inside = cx.debug_bounds("chat-file-1").unwrap();
    cx.simulate_click(inside.center(), Modifiers::default());
    assert_eq!(draft(&view, cx), "first\n@src/main.rs ");
    // The composer keeps the keyboard.
    cx.simulate_input("now");
    assert_eq!(draft(&view, cx), "first\n@src/main.rs now");
}

#[gpui::test]
fn escape_closes_the_list_and_keeps_the_draft(cx: &mut TestAppContext) {
    let folder = checkout(&["README.md"]);
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, in_folder(folder.path()), cx);

    type_and_list("@R", &view, &program, cx);
    assert!(cx.debug_bounds("chat-files").is_some());
    cx.simulate_keystrokes("escape");
    type_and_list("E", &view, &program, cx);
    assert!(cx.debug_bounds("chat-files").is_none());
    assert_eq!(draft(&view, cx), "@RE");
}

#[gpui::test]
fn a_folder_without_a_checkout_says_so_and_lets_enter_send(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, in_folder(folder.path()), cx);

    type_and_list("@", &view, &program, cx);
    assert!(cx.debug_bounds("chat-files-unavailable").is_some());
    type_and_list("alice", &view, &program, cx);
    assert!(cx.debug_bounds("chat-files").is_none());
    cx.simulate_keystrokes("enter");
    assert_eq!(draft(&view, cx), "");
}

#[gpui::test]
fn the_list_shows_it_is_reading_before_the_files_arrive(cx: &mut TestAppContext) {
    let folder = checkout(&["README.md"]);
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, in_folder(folder.path()), cx);

    view.update(cx, |view, cx| {
        let input = view.chats.pane("w1:p1").unwrap().composer.clone().unwrap();
        input.update(cx, |input, cx| input.set_text_quiet("@", cx));
        view.chat_mention_typed("w1:p1", cx);
        let pane = view.chats.pane("w1:p1").unwrap();
        assert!(matches!(
            pane.shown_mentions(cx),
            Some(crate::chat::mentions::Shown::Reading)
        ));
    });
}
