//! Reconstruct both the native window and its on-disk draft store while
//! resuming the real session on a fresh worker socket.
use super::*;
use crate::chat::drafts::Drafts;
use std::{fs, os::unix::fs::PermissionsExt};

fn route(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext, endpoint: &EndpointId) {
    view.update(cx, |w, _| {
        let snapshot = Arc::make_mut(w.live.snapshot.as_mut().unwrap());
        snapshot.agents[0].tokens = vec![(chat::TOKEN.into(), endpoint.to_string())];
    });
}

#[gpui::test]
#[ignore = "needs SHEPRD_TEST_MOLTIS_ACP with a private, enabled helper"]
fn reboot_reopens_the_saved_moltis_choice_and_unsent_draft(cx: &mut TestAppContext) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let root = home.path();
    restart::install(root, "SHEPRD_TEST_MOLTIS_ACP");
    let (saved, listener) = restart::save_with_models(
        root,
        None,
        r#"{"data":[{"id":"fixture-b"},{"id":"fixture-z"}]}"#,
    );
    let chosen = saved.providers[0].models[1].choice.clone();
    assert_ne!(Some(&chosen), saved.default_choice.as_ref());
    let file = root.join("chat-drafts.json");
    cx.update(|cx| Drafts::reopen(file.clone(), cx));
    let draft = "Review this before I send it.";
    let (session, thread) = {
        let endpoint = EndpointId::random();
        let path = endpoint_path(root, &endpoint);
        let _worker = launch(root, &endpoint, None);
        let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
        route(&view, cx, &endpoint);
        let poll = |cx: &mut VisualTestContext| overlay::poll_path(&view, path.clone(), cx);
        wait_until(|| {
            poll(cx);
            view.read_with(cx, |w, _| {
                w.chats.pane("w1:p1").is_some_and(|p| {
                    let t = p.session.transcript();
                    t.status == Status::Idle
                        && t.session.is_some()
                        && t.current_choice(OptionCategory::Model)
                            == saved.default_choice.as_deref()
                })
            })
        });
        let server = listener.try_clone().unwrap();
        let (finish, gate) = mpsc::channel();
        let provider = std::thread::spawn(move || stream_answer(server, gate));
        type_in(&view, "test my setup", cx);
        view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
        wait_until(|| {
            poll(cx);
            cx.debug_bounds("chat-prose").is_some()
        });
        finish.send(()).unwrap();
        provider.join().unwrap();
        wait_until(|| {
            poll(cx);
            view.read_with(cx, |w, _| {
                w.chats.pane("w1:p1").unwrap().session.transcript().status == Status::Idle
            })
        });
        view.update(cx, |w, _| {
            let pane = w.chats.pane_mut("w1:p1").unwrap();
            let option = pane
                .session
                .transcript()
                .option(OptionCategory::Model)
                .unwrap()
                .id
                .clone();
            assert!(pane.choose_model(&option, &chosen));
        });
        wait_until(|| {
            poll(cx);
            view.read_with(cx, |w, _| {
                let pane = w.chats.pane("w1:p1").unwrap();
                pane.model_warning().is_none()
                    && pane
                        .session
                        .transcript()
                        .current_choice(OptionCategory::Model)
                        == Some(chosen.as_str())
            })
        });
        type_in(&view, draft, cx);
        cx.run_until_parked();
        view.read_with(cx, |w, _| {
            let t = w.chats.pane("w1:p1").unwrap().session.transcript();
            (
                t.session.as_ref().unwrap().id.clone(),
                t.thread.as_ref().map(|t| t.id),
            )
        })
    };
    // Flush just before the regular debounce delay. No in-memory draft,
    // model, session transcript or pending command is carried into the view.
    cx.update(|cx| Drafts::reopen(file.clone(), cx));
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
    let disk = fs::read_to_string(&file).unwrap();
    assert!(disk.contains(draft));
    assert!(!disk.contains(&chosen));
    assert!(!disk.contains(&saved.providers[0].endpoint));
    assert!(!disk.contains("First answer"));
    let endpoint = EndpointId::random();
    let path = endpoint_path(root, &endpoint);
    let _worker = launch_in_thread(root, &endpoint, Some(&session), thread);
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    route(&view, cx, &endpoint);
    wait_until(|| {
        overlay::poll_path(&view, path.clone(), cx);
        view.read_with(cx, |w, _| {
            w.chats.pane("w1:p1").is_some_and(|p| {
                let t = p.session.transcript();
                t.status == Status::Idle
                    && t.session.as_ref().is_some_and(|s| s.id == session)
                    && t.current_choice(OptionCategory::Model) == Some(chosen.as_str())
            })
        })
    });
    assert_eq!(composer_text(&view, cx), draft);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    overlay::poll_path(&view, path, cx);
    view.read_with(cx, |w, _| {
        let p = w.chats.pane("w1:p1").unwrap();
        let t = p.session.transcript();
        assert!(models::is_moltis(t));
        assert!(
            t.entries
                .iter()
                .any(|e| matches!(&e.kind,EntryKind::Agent{text} if text=="First answer"))
        );
        assert_eq!(t.thread.as_ref().map(|t| t.id), thread);
        assert!(!p.session.sending_prompt());
        assert!(t.queued.is_empty());
    });
    assert_eq!(composer_text(&view, cx), draft);
    restart::unused(&listener);
}
