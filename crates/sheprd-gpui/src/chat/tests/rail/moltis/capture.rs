//! Drive a real GPUI window over the same disposable peer as the click tests.
use super::*;
use crate::chat::{link::Link, rail_folds::RailSection};
use gpui::{AppContext, Bounds, px, size};

#[test]
#[ignore = "requires isolated Xvfb and SHEPRD_ACTIVITY_CAPTURE"]
fn isolated_activity_window() {
    let dir = PathBuf::from(std::env::var_os("SHEPRD_ACTIVITY_CAPTURE").unwrap());
    assert!(dir.is_absolute() && dir.is_dir());
    assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
    assert_eq!(
        std::env::var("DISPLAY").unwrap(),
        std::env::var("SHEPRD_ACTIVITY_XVFB").unwrap()
    );
    const TITLE: &str = "Lumen activity";
    let models = std::env::var_os("SHEPRD_MODELS_PICKER_CAPTURE").is_some();
    let light = std::env::var_os("SHEPRD_MODELS_LIGHT").is_some();
    let mut program = Program::new();
    let path = program.path.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = program.accept();
        send(
            &mut stream,
            &ServerMessage::Welcome {
                agent: "Lumen".into(),
                pane: Some("w1:p1".into()),
                version: VERSION,
            },
        );
        let initial = if models {
            sign_in::moltis_models("")
        } else {
            jobs(true)
        };
        send(&mut stream, &initial);
        program.stop();
        stream
    });
    let keep = std::rc::Rc::new(crate::window::MockPeer::new());
    let peer = keep.clone();
    gpui_platform::application()
        .with_assets(crate::icons::Icons)
        .run(move |cx| {
            let bounds = Bounds::centered(None, size(px(1350.), px(900.)), cx);
            let opening = cx.open_window(
                crate::aux_window::options(bounds, size(px(680.), px(560.)), TITLE),
                move |window, cx| {
                    cx.new(|cx| {
                        let mut view = overlay::fixture(&peer, ConnectTarget::Local, window, cx);
                        if models {
                            let name = if light {
                                "GitHub Light Default"
                            } else {
                                "GitHub Dark Default"
                            };
                            view.theme = crate::config::Theme::builtin(name).unwrap();
                            view.config.theme = name.into();
                        }
                        // Fill the native window instead of retaining the
                        // mock terminal's headless 80 by 24 cell surface.
                        let surface = Arc::make_mut(view.live.surface.as_mut().unwrap());
                        let pane = &mut surface.panes[0];
                        surface.frame.width = 132;
                        surface.frame.height = 41;
                        pane.rect.width = surface.frame.width;
                        pane.rect.height = surface.frame.height;
                        pane.inner_rect = pane.rect;
                        let snapshot = Arc::make_mut(view.live.snapshot.as_mut().unwrap());
                        snapshot.agents[0].display_agent = Some("Lumen".into());
                        snapshot.agents[0].name = Some("Review release notes".into());
                        view
                    })
                },
            );
            cx.spawn(async move |cx| {
                let _keep = keep;
                let handle = opening.await.unwrap();
                let start = Instant::now();
                loop {
                    let ready = handle
                        .update(cx, |view, window, cx| {
                            view.poll_chats_with(
                                &mut |_, since, resend| Link::start(path.clone(), since, resend),
                                window,
                                cx,
                            );
                            view.chats.pane("w1:p1").is_some_and(|p| p.attached())
                        })
                        .unwrap();
                    if ready {
                        break;
                    }
                    assert!(start.elapsed() < WAIT);
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                }
                let _stream = cx
                    .background_executor()
                    .spawn(async move { server.join().unwrap() })
                    .await;
                let captures = if models {
                    [("unavailable", true), ("picker", false)]
                } else {
                    [("rail", true), ("table", false)]
                };
                for (name, rail) in captures {
                    handle
                        .update(cx, |view, window, cx| {
                            let pane = view.chats.pane_mut("w1:p1").unwrap();
                            pane.rail = !models && rail;
                            if !models && rail {
                                pane.rail_folds
                                    .toggle_ended(RailSection::Subagents, crate::motion::now());
                            }
                            pane.running
                                .set(!models && !rail, crate::motion::now(), true);
                            if models && rail {
                                let draft = "Please check the migration notes before publishing.";
                                pane.composer.as_ref().unwrap().update(cx, |input, cx| {
                                    input.set_text_at(draft, draft.len(), cx)
                                });
                            }
                            if models && !rail {
                                view.toggle_chat_menu(
                                    "w1:p1",
                                    crate::chat::chats::Menu::Setting("model".into()),
                                    window,
                                    cx,
                                );
                            }
                            window.set_window_title(TITLE);
                            cx.notify();
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let suffix = if !models {
                        ""
                    } else if light {
                        "-light"
                    } else {
                        "-dark"
                    };
                    let path = dir.join(format!("{name}{suffix}.png"));
                    cx.background_executor()
                        .spawn(async move { crate::test_capture::capture(TITLE, path) })
                        .await
                        .expect("capture Lumen activity window");
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
