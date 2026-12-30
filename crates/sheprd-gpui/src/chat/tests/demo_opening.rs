//! A fresh demo opens on a chat wide enough for its right pane.

use super::overlay::open;
use crate::chat::view::rail;
use gpui::{Bounds, TestAppContext, point, px, size};
use sheprd_client::ConnectTarget;
use sheprd_core_client::Core;
use sheprd_demo::{Host, Journal, Preset, Server};

/// The opening tab's first pane, by the share of the window's body it takes.
fn opening_chat(preset: Preset) -> f32 {
    let dir = tempfile::tempdir().unwrap();
    let scene = preset.scenes().remove(0);
    let host = Host {
        name: scene.host().into(),
        scene,
        projects: dir.path().join("projects"),
        chats: None,
    };
    let server = Server::new(&host, Journal::default()).unwrap();
    let core = Core::over_stream(server.connect().unwrap()).unwrap();
    let (spaces, _) = sheprd_core_client::spaces::read(&core).unwrap();
    let panes = &spaces.tabs()[0].panes;
    let rects = panes.rects();
    assert_eq!(rects.len(), 2, "the chat and its tests");
    rects[0].1.width
}

#[gpui::test]
fn the_demos_opening_chat_has_room_for_its_right_pane_at_the_default_size(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    view.update(cx, |view, cx| {
        view.config.sidebar_style.activity_bar = true;
        cx.notify();
    });
    cx.simulate_resize(crate::app::DEFAULT_SIZE);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let sidebar = cx.debug_bounds("sidebar").unwrap();
    let body = crate::app::DEFAULT_SIZE.width - sidebar.right();
    assert!(sidebar.right() > px(200.), "the sidebar and its bar show");
    for preset in [Preset::Starter, Preset::Team] {
        let width = body * opening_chat(preset);
        let chat = Bounds::new(point(px(0.), px(0.)), size(width, px(700.)));
        assert!(rail::fits(chat), "{preset:?} gives the chat {width:?}");
    }
}
