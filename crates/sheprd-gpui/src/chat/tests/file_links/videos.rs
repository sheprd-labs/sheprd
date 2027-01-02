use crate::chat::tests::{
    Program, agent, cursor,
    file_links::{attachments::assert_external, document_link},
    overlay::{attach_with, open, poll},
    snapshot, wait_until,
};
use crate::chat::{
    video::{Card, Remote},
    visual::VisualId,
};
use crate::library::service::Service;
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use sheprd_chat_protocol::{
    EntryId, ServerMessage, Transcript,
    thread::{Thread, ThreadId},
};
use sheprd_client::ConnectTarget;
use sheprd_library::{Author, Content, Filter, Host, Kind, Library, New, Source};
use std::path::{Path, PathBuf};

const SCREEN: &str = "chat-video-screen";

fn ssh() -> ConnectTarget {
    ConnectTarget::Ssh {
        target: "synthetic-host".into(),
        session: "default".into(),
    }
}

/// Another computer's library with `bytes` sent as a video in `thread`,
/// pulled into the one here. The path it was sent from is gone.
fn pulled(dir: &Path, thread: ThreadId, bytes: &[u8]) -> (PathBuf, String, uuid::Uuid) {
    let sent = dir.join("there").join("clip.mp4");
    std::fs::create_dir(dir.join("there")).unwrap();
    std::fs::write(&sent, bytes).unwrap();
    let mut there = Library::open(&dir.join("remote").join("library.sqlite3")).unwrap();
    let new = New {
        kind: Kind::Media,
        author: Author::Agent,
        at: 1,
        title: Some("Walkthrough".into()),
        detail: None,
        url: None,
        name: Some("clip.mp4".into()),
        mime: Some("video/mp4".into()),
        content: Content::File(sent.clone()),
        source: Source {
            entry: 1,
            session: thread.to_string(),
            ..Source::default()
        },
    };
    let host = Host {
        id: "studio".into(),
        label: "studio".into(),
    };
    let id = there.record(&host, new).unwrap();
    std::fs::remove_file(&sent).unwrap();
    let here = dir.join("here").join("library.sqlite3");
    let page = there.export(None, 0).unwrap();
    Library::open(&here)
        .unwrap()
        .import("ssh:studio", page)
        .unwrap();
    (here, format!("[Walkthrough](<{}>)", sent.display()), id)
}

fn threaded(thread: ThreadId, text: &str) -> ServerMessage {
    let mut transcript = Transcript::new("Claude");
    transcript.entries = vec![agent(1, text)];
    transcript.thread = Some(Thread::new(thread, sheprd_chat_protocol::Agent::Claude));
    ServerMessage::Snapshot {
        cursor: cursor(1, 0),
        transcript: Box::new(transcript),
    }
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).unwrap();
    cx.simulate_click(bounds.center(), Modifiers::default());
}

#[gpui::test]
fn a_video_from_another_computer_shows_as_one_and_plays(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let thread = ThreadId::random();
    let (path, text, id) = pulled(dir.path(), thread, b"a small video");
    Library::open(&path)
        .unwrap()
        .add_copy(id, b"a small video")
        .unwrap();
    cx.update(|cx| cx.set_global(Service::new(path)));
    let (view, _peer, cx) = open(cx, ssh());
    let program = Program::new();
    let _stream = attach_with(&view, &program, threaded(thread, &text), cx);
    assert!(cx.debug_bounds("chat-file-card").is_none());
    wait_until(|| {
        cx.run_until_parked();
        poll(&view, &program, cx);
        cx.debug_bounds("chat-file-external").is_some()
    });
    assert!(
        cx.debug_bounds("chat-file-reveal").is_none(),
        "the library's folder is its own"
    );
    click(SCREEN, cx);
    wait_until(|| {
        cx.run_until_parked();
        cx.opened_url().is_some()
    });
    let opened = url::Url::parse(&cx.opened_url().unwrap())
        .unwrap()
        .to_file_path()
        .unwrap();
    assert_eq!(opened.file_name().unwrap(), "clip.mp4");
    assert_eq!(std::fs::read(opened).unwrap(), b"a small video");
}

#[gpui::test]
fn a_large_video_waits_for_a_press_and_says_why_it_cannot_come(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let thread = ThreadId::random();
    let (path, text, _) = pulled(dir.path(), thread, &vec![7; 9 * 1024 * 1024]);
    cx.update(|cx| cx.set_global(Service::new(path)));
    let (view, _peer, cx) = open(cx, ssh());
    let program = Program::new();
    let _stream = attach_with(&view, &program, threaded(thread, &text), cx);
    let remote = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        poll(&view, &program, cx);
        view.read_with(cx, |view, _| {
            let chat = view.chats.panes().next().unwrap();
            let destination = text
                .trim_start_matches("[Walkthrough](<")
                .trim_end_matches(">)");
            let card = Card::new(chat, EntryId(1), destination);
            format!("{:?}", view.chats.videos.remote(&card.unwrap()))
        })
    };
    wait_until(|| remote(cx).contains("Large(9437184)"));
    assert!(cx.debug_bounds("chat-file-external").is_none());
    click(SCREEN, cx);
    wait_until(|| remote(cx).contains("studio is not connected"));
    assert!(cx.opened_url().is_none());
}

#[gpui::test]
fn a_press_while_a_large_video_is_looked_up_asks_for_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let thread = ThreadId::random();
    let (path, text, _) = pulled(dir.path(), thread, &vec![7; 9 * 1024 * 1024]);
    cx.update(|cx| cx.set_global(Service::new(path)));
    let (view, _peer, cx) = open(cx, ssh());
    let program = Program::new();
    let _stream = attach_with(&view, &program, threaded(thread, &text), cx);
    let destination = text
        .trim_start_matches("[Walkthrough](<")
        .trim_end_matches(">)");
    let card = view.read_with(cx, |view, _| {
        let chat = view.chats.panes().next().unwrap();
        Card::new(chat, EntryId(1), destination).unwrap()
    });
    view.update(cx, |view, cx| {
        view.chats.videos.want(&card);
        view.poll_chat_videos(|_| true, cx);
        assert!(matches!(
            view.chats.videos.remote(&card),
            Some(Remote::Fetching)
        ));
        view.toggle_chat_video(&card, cx);
        assert!(view.chats.videos.opening(&card));
    });
    wait_until(|| {
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            matches!(view.chats.videos.remote(&card), Some(Remote::Failed(_)))
        })
    });
    view.read_with(cx, |view, _| assert!(!view.chats.videos.opening(&card)));
}

#[gpui::test]
fn the_rail_finds_the_frame_of_a_video_linked_by_url(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a clip.mp4");
    std::fs::write(&path, b"video").unwrap();
    let url = url::Url::from_file_path(&path).unwrap();
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let text = format!("[Clip]({url})");
    let _stream = attach_with(
        &view,
        &program,
        snapshot(cursor(1, 0), vec![agent(1, &text)]),
        cx,
    );
    let mut library = Library::open(&dir.path().join("library").join("library.sqlite3")).unwrap();
    let host = Host {
        id: "here".into(),
        label: "here".into(),
    };
    let new = New {
        kind: Kind::Media,
        author: Author::Agent,
        at: 1,
        title: None,
        detail: None,
        url: None,
        name: None,
        mime: Some("video/mp4".into()),
        content: Content::File(path),
        source: Source {
            entry: 1,
            ..Source::default()
        },
    };
    library.record(&host, new).unwrap();
    let items = library.list(&Filter::default(), 1).unwrap();
    view.read_with(cx, |view, _| {
        let chat = view.chats.panes().next().unwrap();
        assert_eq!(
            Card::preview(chat, &items[0]),
            Some(VisualId::of(("file-thumbnail", url.as_str())))
        );
    });
}

/// Past the size a thumbnail is made for, and sparse, so it takes no room.
#[gpui::test]
fn a_video_too_large_for_a_thumbnail_still_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.webm");
    std::fs::File::create(&path)
        .unwrap()
        .set_len(1024 * 1024 * 1024 + 1)
        .unwrap();
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let text = document_link("Clip", &path);
    let _stream = attach_with(
        &view,
        &program,
        snapshot(cursor(1, 0), vec![agent(1, &text)]),
        cx,
    );
    click(SCREEN, cx);
    assert_external(cx, &path);
}

#[gpui::test]
fn a_video_its_computer_never_listed_opens_nothing_here(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let here = dir.path().join("private.mp4");
    std::fs::write(&here, b"a file of this computer").unwrap();
    let path = dir.path().join("library").join("library.sqlite3");
    Library::open(&path).unwrap();
    cx.update(|cx| cx.set_global(Service::new(path)));
    let (view, _peer, cx) = open(cx, ssh());
    let program = Program::new();
    let text = document_link("Clip", &here);
    let _stream = attach_with(&view, &program, threaded(ThreadId::random(), &text), cx);
    poll(&view, &program, cx);
    click(SCREEN, cx);
    for _ in 0..5 {
        poll(&view, &program, cx);
        cx.run_until_parked();
    }
    assert!(cx.opened_url().is_none());
    assert!(cx.debug_bounds("chat-file-external").is_none());
}

#[gpui::test]
fn a_video_here_that_cannot_play_in_the_chat_opens_outside(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.webm");
    std::fs::write(&path, b"video").unwrap();
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let text = document_link("Clip", &path);
    let _stream = attach_with(
        &view,
        &program,
        snapshot(cursor(1, 0), vec![agent(1, &text)]),
        cx,
    );
    for selector in [
        "chat-file-external",
        "chat-file-reveal",
        "chat-file-download",
        "chat-file-copy",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    click(SCREEN, cx);
    assert_external(cx, &path);
}

#[test]
fn times_read_as_a_player_shows_them() {
    for (seconds, shown) in [
        (-1., "0:00"),
        (23.9, "0:23"),
        (600., "10:00"),
        (3723., "1:02:03"),
    ] {
        assert_eq!(crate::chat::video::clock(seconds), shown);
    }
}
