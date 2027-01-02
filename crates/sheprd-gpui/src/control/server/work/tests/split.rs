//! `tab split` splits the caller's own pane, whatever is in focus.
use super::*;
use crate::control::protocol::work::{Reply, remote::Request};
use crate::{
    browser::{Location, Store},
    control::server::RemoteServed,
    core_terminals::{Host, panes::Panes},
    remote_work::Target,
};
use sheprd_backend::{TerminalId, TerminalInfo};
use sheprd_client::protocol::AgentStatus;

fn started(name: &str) -> TerminalInfo {
    TerminalInfo {
        agent: AgentStatus::Unknown,
        cwd: None,
        foreground: None,
        id: TerminalId::new(name).unwrap(),
        labels: Default::default(),
        name: None,
        reporter: None,
        state: sheprd_backend::RunState::Running,
        title: None,
    }
}

#[gpui::test]
fn a_remote_split_goes_beside_its_caller_and_answers_with_the_pane(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    let (placed, failed, tab) = cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let target = sheprd_client::ConnectTarget::Ssh {
                target: "nobody@invalid.invalid".into(),
                session: "work".into(),
            };
            view.endpoints.push(crate::endpoint::Endpoint::new(
                "ssh:work".into(),
                "Work host".into(),
                target.clone(),
                true,
            ));
            view.selected_endpoint = 1;
            view.live.snapshot = None;
            view.config.herdr_2_terminals = true;
            view.core_terminals.pause_spawns_for_test();
            let scope = crate::browser::scope(&view.endpoints[1]);
            view.core_terminals.set_remote_hub_for_test(
                scope.clone(),
                target,
                crate::core_terminals::Hub::with_join(|_| {
                    Err(crate::core_terminals::Error::NotBundled)
                }),
            );
            let terminal = TerminalId::new("t1").unwrap();
            let location = Location::core_terminal(Panes::single(terminal.clone()), false);
            let path = std::path::Path::new("/home/me/tools");
            let id = view
                .open_kept_workspace(Some("tools"), path, location, window, cx)
                .unwrap();
            let tab = cx
                .global::<Store>()
                .in_workspace(&scope, &id)
                .next()
                .unwrap()
                .id;
            let host = Host::Remote(scope.clone());
            view.core_terminals
                .show_on_host_for_test(tab, host, terminal.clone());
            view.core_terminals.place_for_test(tab, scope.clone(), &id);
            // The person looks at another host meanwhile.
            view.selected_endpoint = 0;
            let caller = Target {
                scope: &scope,
                tab,
                terminal: &terminal,
                workspace: &id,
            };
            let mut ask = |view: &mut SheprdWindow, outcome, cx: &mut gpui::Context<_>| {
                let request = Request {
                    version: 1,
                    window: None,
                    operation: WorkOp::SplitPane { right: false },
                };
                let answer =
                    match view.serve_remote_work_deferred(caller, request, None, window, cx) {
                        RemoteServed::Starting(answer) => answer,
                        other => panic!("a split being started, got {other:?}"),
                    };
                assert_eq!(answer.poll(), None, "answered before it is placed");
                view.finish_wanted_for_test(outcome, window, cx);
                answer
            };
            let placed = ask(view, Ok(started("t2")), cx);
            let failed = ask(view, Err(sheprd_core_client::Error::Busy), cx);
            (placed, failed, tab)
        })
    });
    cx.run_until_parked();
    assert!(
        matches!(placed.poll(), Some(Response::Work { reply: Reply::PaneSplit { pane } }) if pane == "t2")
    );
    assert_eq!(
        error_code(&failed.poll().expect("an answer")),
        Some(ErrorCode::Failed)
    );
    view.update(cx, |view, _| {
        let panes: Vec<_> = (view.core_terminals.tab_terminals(tab).into_iter())
            .map(ToString::to_string)
            .collect();
        assert_eq!(panes, ["t1", "t2"]);
        assert_eq!(view.selected_endpoint, 0);
    });
}
