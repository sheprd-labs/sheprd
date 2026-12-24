//! Reopen Closed Tab for a herdr-core chat tab: closing it records its
//! agent, folder, and session, and reopening it starts a chat that
//! continues the session where the agent can load it.

use super::*;
use crate::{
    browser::{ClosedChatTab, ClosedTab, Location, Store},
    core_terminals::Purpose,
};
use sheprd_chat_protocol::{Agent, SessionInfo};
use std::path::PathBuf;

const SESSION: &str = "0c6f0c39-3c1e-4b7e-9a51-6d1b8e2d7f10";

/// Gives the attached chat a session in `/src/api`, as the agent reports
/// it once the chat started.
fn with_session(
    view: &Entity<SheprdWindow>,
    stream: &mut Peer,
    program: &Program,
    cx: &mut VisualTestContext,
) {
    let mut transcript = Transcript::new("Claude");
    transcript.entries = vec![agent(1, "Ready.")];
    transcript.status = Status::Idle;
    transcript.session = Some(SessionInfo {
        restored_entries: Default::default(),
        can_steer: false,
        continued: None,
        cwd: Some("/src/api".into()),
        id: SESSION.into(),
        title: None,
    });
    send(
        stream,
        &ServerMessage::Snapshot {
            cursor: cursor(2, 0),
            transcript: Box::new(transcript),
        },
    );
    let key = view.read_with(cx, |view, _| {
        view.core_chat_key(TabId::test(DRIVEN), &id("t1"))
    });
    wait_until(|| {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.poll_chats_with(
                    &mut |_, since, resend| {
                        crate::chat::link::Link::start(program.path.clone(), since, resend)
                    },
                    window,
                    cx,
                );
            });
        });
        view.read_with(cx, |view, _| {
            view.chats
                .pane(&key)
                .is_some_and(|chat| chat.session.transcript().session.is_some())
        })
    });
}

fn closed(session: Option<&str>) -> ClosedChatTab {
    ClosedChatTab {
        workspace_id: "w1".into(),
        agent: Agent::Claude,
        cwd: Some(PathBuf::from("/src/api")),
        session: session.map(str::to_owned),
    }
}

/// Puts the fixture's chat tab in the store, under the id it gets there.
fn in_store(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> TabId {
    let (scope, workspace) = view.read_with(cx, |view, _| view.browser_key().unwrap());
    cx.update(|_, cx| {
        if cx.try_global::<Store>().is_none() {
            Store::default().install(cx);
        }
        view.update(cx, |view, cx| {
            let panes = view.core_terminals.tab_terminals(TabId::test(DRIVEN));
            let mut layout = Panes::single(panes[0].clone());
            for pair in panes.windows(2) {
                let axis = crate::core_terminals::panes::Axis::Row;
                layout.split(pair[0], axis, pair[1].clone()).unwrap();
            }
            let location = Location::core_terminal(layout, false);
            let tab = Store::update(cx, |store| {
                store.open(scope, &workspace, Some(location), None)
            })
            .unwrap();
            view.core_terminals.retab_for_test(TabId::test(DRIVEN), tab);
            tab
        })
    })
}

#[gpui::test]
fn closing_a_chat_tab_records_its_agent_folder_and_session(cx: &mut TestAppContext) {
    let (view, mut stream, program, cx) = attached(cx);
    with_session(&view, &mut stream, &program, cx);
    let (scope, workspace) = view.read_with(cx, |view, _| view.browser_key().unwrap());
    let tab = in_store(&view, cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.close_browser_tab(tab, window, cx)));
    let recorded = cx.update(|_, cx| {
        cx.global::<Store>()
            .peek_closed(&scope, &workspace)
            .cloned()
    });
    let expected = ClosedChatTab {
        workspace_id: workspace,
        ..closed(Some(SESSION))
    };
    assert_eq!(recorded, Some(ClosedTab::Chat(expected)));
}

#[gpui::test]
fn reopening_a_chat_whose_session_runs_shows_its_tab(cx: &mut TestAppContext) {
    let (view, mut stream, program, cx) = attached(cx);
    with_session(&view, &mut stream, &program, cx);
    let (scope, workspace) = view.read_with(cx, |view, _| view.browser_key().unwrap());
    let tab = in_store(&view, cx);
    let pick = crate::browser::Pick::Page(tab);
    assert!(!view.read_with(cx, |view, _| view.group_shows(&pick)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.core_terminals.pause_spawns_for_test();
            let closed = ClosedChatTab {
                workspace_id: workspace,
                ..closed(Some(SESSION))
            };
            assert!(view.reopen_closed_chat(&scope, &closed, window, cx));
            assert!(
                view.core_terminals.last_wanted_for_test().is_none(),
                "no second chat"
            );
        })
    });
    assert!(view.read_with(cx, |view, _| view.group_shows(&pick)));
}

#[gpui::test]
fn only_a_local_chat_keeps_its_session(cx: &mut TestAppContext) {
    let (view, mut stream, program, cx) = attached(cx);
    with_session(&view, &mut stream, &program, cx);
    view.read_with(cx, |view, _| {
        let key = view.core_chat_key(TabId::test(DRIVEN), &id("t1"));
        let here = view.closed_chat_tab(&key, "w1", true, None).unwrap();
        assert_eq!(here, closed(Some(SESSION)));
        // Another computer's agent keeps its sessions there.
        let there = view.closed_chat_tab(&key, "w1", false, None).unwrap();
        assert_eq!(there, closed(None));
    });
}

#[gpui::test]
fn a_reopened_chat_continues_its_session_in_its_workspace(cx: &mut TestAppContext) {
    let peer = crate::window::MockPeer::advertising(&["tab.create"]);
    let (view, cx) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            start::local_window(view, &peer, cx);
            view.core_terminals.pause_spawns_for_test();
            let (scope, workspace) = view.browser_key().unwrap();
            let closed = ClosedChatTab {
                workspace_id: workspace.clone(),
                ..closed(Some(SESSION))
            };
            assert!(view.reopen_closed_chat(&scope, &closed, window, cx));
            let (purpose, spawn) = view.core_terminals.last_wanted_for_test().unwrap();
            assert!(matches!(
                purpose,
                Purpose::Tab { workspace: queued, focus: true, .. } if *queued == workspace
            ));
            assert_eq!(
                spawn.cwd.as_deref(),
                Some(PathBuf::from("/src/api").as_path())
            );
            let resume = spawn.argv.iter().position(|word| word == "--resume");
            assert_eq!(
                resume
                    .and_then(|at| spawn.argv.get(at + 1))
                    .map(String::as_str),
                Some(SESSION),
                "{:?}",
                spawn.argv
            );
            // The session is claimed until its chat shows: no second writer.
            assert!(!view.reopen_closed_chat(&scope, &closed, window, cx));
            assert!(view.flash.is_some());
        })
    });
}

#[gpui::test]
fn a_chat_without_a_session_reopens_afresh_in_its_folder(cx: &mut TestAppContext) {
    let peer = crate::window::MockPeer::advertising(&["tab.create"]);
    let (view, cx) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            start::local_window(view, &peer, cx);
            view.core_terminals.pause_spawns_for_test();
            let (scope, workspace) = view.browser_key().unwrap();
            let closed = ClosedChatTab {
                workspace_id: workspace,
                ..closed(None)
            };
            assert!(view.reopen_closed_chat(&scope, &closed, window, cx));
            let (_, spawn) = view.core_terminals.last_wanted_for_test().unwrap();
            assert_eq!(
                spawn.cwd.as_deref(),
                Some(PathBuf::from("/src/api").as_path())
            );
            assert!(!spawn.argv.iter().any(|word| word == "--resume"));
        })
    });
}
