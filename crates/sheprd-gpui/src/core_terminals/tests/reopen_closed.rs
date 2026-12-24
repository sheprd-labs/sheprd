//! Reopen Closed Tab for herdr-core tabs: a closed tab is recorded with its
//! folder and name, reopens as a new shell there, and with
//! `[undo_close_tab]` on waits hidden, its terminals running, until the
//! undo window passes.

use super::commands::{id, window_with_split};
use crate::{
    SheprdWindow,
    browser::{ClosedCoreTab, ClosedTab, Location, Pick, Store, TabId},
    config::{TerminalBackend, UndoCloseTab},
    core_terminals::{Host, Purpose, panes::Panes},
};
use gpui::{Entity, VisualTestContext};
use sheprd_backend::{RunState, TerminalInfo};
use sheprd_client::protocol::AgentStatus;
use std::{path::PathBuf, time::Duration};

fn info(name: &str, cwd: &str) -> TerminalInfo {
    TerminalInfo {
        agent: AgentStatus::Unknown,
        cwd: Some(PathBuf::from(cwd)),
        foreground: None,
        id: id(name),
        labels: Default::default(),
        name: None,
        reporter: None,
        state: RunState::Running,
        title: None,
    }
}

/// A window with herdr-core tab "api" of terminal `a` in `/src/api`.
fn api_tab(cx: &mut gpui::TestAppContext) -> (Entity<SheprdWindow>, &mut VisualTestContext, TabId) {
    let (view, cx, tab) = window_with_split(cx, &["a"]);
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.core_terminals.pause_spawns_for_test();
            view.core_terminals.infos.insert(info("a", "/src/api"));
            view.core_terminals.tabs.get_mut(&tab).unwrap().name = Some("api".into());
        })
    });
    (view, cx, tab)
}

fn last_closed(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> Option<ClosedTab> {
    cx.update(|_, cx| {
        let (scope, workspace) = view.read(cx).browser_key().unwrap();
        cx.global::<Store>()
            .peek_closed(&scope, &workspace)
            .cloned()
    })
}

fn undo(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext, seconds: u64) {
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.config.undo_close_tab = UndoCloseTab {
                enabled: true,
                window: Duration::from_secs(seconds),
            };
        })
    });
}

fn hidden(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext, tab: TabId) -> bool {
    view.read_with(cx, |view, _| {
        let key = view.browser_key().unwrap();
        view.browser.hidden.hides(&key, &Pick::Page(tab))
    })
}

#[gpui::test]
fn a_closed_tab_reopens_as_a_named_shell_in_its_folder(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.close_browser_tab(tab, window, cx)));
    let workspace = view.read_with(cx, |view, _| view.browser_key().unwrap().1);
    let closed = ClosedCoreTab {
        workspace_id: workspace.clone(),
        cwd: Some(PathBuf::from("/src/api")),
        name: Some("api".into()),
        backend: TerminalBackend::Core,
    };
    assert_eq!(last_closed(&view, cx), Some(ClosedTab::Core(closed)));
    let ending = cx.update(|_, cx| Store::update(cx, Store::take_ending));
    assert_eq!(
        ending,
        vec![(Host::Local, id("a"))],
        "its terminal still ends"
    );

    cx.update(|window, cx| view.update(cx, |view, cx| view.reopen_closed_tab(window, cx)));
    assert_eq!(last_closed(&view, cx), None, "taken from the list");
    view.read_with(cx, |view, _| {
        let (purpose, spawn) = view.core_terminals.last_wanted_for_test().unwrap();
        assert!(matches!(
            purpose,
            Purpose::Tab { workspace: queued, focus: true, .. } if *queued == workspace
        ));
        assert_eq!(
            spawn.cwd.as_deref(),
            Some(PathBuf::from("/src/api").as_path())
        );
        assert!(spawn.argv.is_empty(), "the host's shell");
    });
    // Once the shell starts, its tab carries the closed tab's name.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.finish_wanted_for_test(Ok(info("b", "/src/api")), window, cx);
        })
    });
    let names: Vec<Option<String>> = cx.update(|_, cx| {
        let (scope, workspace) = view.read(cx).browser_key().unwrap();
        (cx.global::<Store>().in_workspace(&scope, &workspace))
            .filter_map(|tab| match &tab.location {
                Some(Location::CoreTerminal { name, .. }) => Some(name.clone()),
                _ => None,
            })
            .collect()
    });
    assert_eq!(names, vec![Some("api".to_owned())]);
}

#[gpui::test]
fn a_closed_tab_comes_after_an_earlier_closed_page(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    cx.update(|window, cx| {
        let (scope, workspace) = view.read(cx).browser_key().unwrap();
        let url = crate::browser::WebUrl::try_from("https://example.com/a").unwrap();
        let page = Store::update(cx, |store| {
            store.open(scope, &workspace, Some(Location::Web { url }), None)
        })
        .unwrap();
        view.update(cx, |view, cx| {
            view.close_browser_tab(page, window, cx);
            view.close_browser_tab(tab, window, cx);
        });
    });
    assert!(matches!(last_closed(&view, cx), Some(ClosedTab::Core(_))));
    cx.update(|window, cx| view.update(cx, |view, cx| view.reopen_closed_tab(window, cx)));
    assert!(matches!(last_closed(&view, cx), Some(ClosedTab::Page(_))));
}

#[gpui::test]
fn a_tab_a_move_emptied_is_not_recorded(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            // A move takes the tab's views before it closes the tab.
            view.core_terminals.tabs.remove(&tab);
            view.close_browser_tab(tab, window, cx);
        })
    });
    assert_eq!(last_closed(&view, cx), None);
}

#[gpui::test]
fn with_undo_a_closed_tab_waits_hidden_and_comes_back_running(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    undo(&view, cx, 10);
    cx.update(|window, cx| view.update(cx, |view, cx| view.close_tab_with_undo(tab, window, cx)));
    assert!(hidden(&view, cx, tab));
    cx.update(|_, cx| {
        let store = cx.global::<Store>();
        assert!(store.get(tab).is_some(), "still open while it waits");
        assert!(!store.has_ending(), "its terminal still runs");
    });
    assert_eq!(last_closed(&view, cx), None);

    cx.update(|window, cx| view.update(cx, |view, cx| view.reopen_closed_tab(window, cx)));
    assert!(!hidden(&view, cx, tab));
    assert!(view.read_with(cx, |view, _| view.browser.undo.is_empty()));
    cx.update(|_, cx| assert!(cx.global::<Store>().get(tab).is_some()));
}

#[gpui::test]
fn with_undo_a_closed_tab_closes_once_its_window_passes(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    undo(&view, cx, 0);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.close_tab_with_undo(tab, window, cx);
            view.poll_undo_close(cx);
        })
    });
    assert!(!hidden(&view, cx, tab));
    cx.update(|_, cx| assert!(cx.global::<Store>().get(tab).is_none()));
    let ending = cx.update(|_, cx| Store::update(cx, Store::take_ending));
    assert_eq!(ending, vec![(Host::Local, id("a"))]);
    assert!(matches!(
        last_closed(&view, cx),
        Some(ClosedTab::Core(closed)) if closed.name.as_deref() == Some("api")
    ));
}

/// Closes `tab` with undo on, then lets the window go before it is due.
fn close_then_flush(
    view: &Entity<SheprdWindow>,
    cx: &mut VisualTestContext,
    tab: TabId,
    meanwhile: impl FnOnce(&mut gpui::App),
) -> Vec<(Host, sheprd_backend::TerminalId)> {
    undo(view, cx, 10);
    cx.update(|window, cx| view.update(cx, |view, cx| view.close_tab_with_undo(tab, window, cx)));
    assert!(hidden(view, cx, tab));
    cx.update(|_, cx| meanwhile(cx));
    cx.update(|_, cx| view.update(cx, |view, cx| view.flush_undo_close(cx)));
    view.read_with(cx, |view, _| {
        view.core_terminals.unended.lock().unwrap().clone()
    })
}

#[gpui::test]
fn with_undo_the_keyboard_leaves_a_hidden_tab(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    undo(&view, cx, 10);
    cx.update(|window, cx| {
        assert!(
            view.read(cx)
                .core_terminals
                .tab_holds_focus(tab, window, cx)
        );
        view.update(cx, |view, cx| view.close_tab_with_undo(tab, window, cx));
        assert!(
            !view
                .read(cx)
                .core_terminals
                .tab_holds_focus(tab, window, cx)
        );
    });
    assert!(hidden(&view, cx, tab));
}

#[gpui::test]
fn a_window_going_ends_its_waiting_tabs_terminals(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    let ended = close_then_flush(&view, cx, tab, |_| {});
    assert_eq!(ended, vec![(Host::Local, id("a"))]);
    cx.update(|_, cx| assert!(cx.global::<Store>().get(tab).is_none()));
}

#[gpui::test]
fn a_window_going_spares_a_terminal_another_tab_holds(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    let (scope, workspace) = view.read_with(cx, |view, _| view.browser_key().unwrap());
    let ended = close_then_flush(&view, cx, tab, |cx| {
        // Another window moved the pane to a tab of its own meanwhile.
        let location = Location::core_terminal(Panes::single(id("a")), false);
        Store::update(cx, |store| {
            store.open(scope, &workspace, Some(location), None)
        });
    });
    assert_eq!(ended, Vec::new());
    cx.update(|_, cx| assert!(cx.global::<Store>().get(tab).is_none()));
}

#[gpui::test]
fn a_window_going_leaves_a_waiting_tab_moved_elsewhere_open(cx: &mut gpui::TestAppContext) {
    let (view, cx, tab) = api_tab(cx);
    let ended = close_then_flush(&view, cx, tab, |cx| {
        // Another window moved the tab to another workspace meanwhile.
        Store::update(cx, |store| store.move_to_workspace(tab, "elsewhere"));
    });
    assert_eq!(ended, Vec::new());
    cx.update(|_, cx| assert!(cx.global::<Store>().get(tab).is_some()));
}
