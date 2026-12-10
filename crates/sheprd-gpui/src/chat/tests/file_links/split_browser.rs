use super::*;
use crate::config::chat::{ChatConfig, LinkBindings};
use crate::{
    browser::{Location, Pick, Shown, Store, TabId, WebUrl},
    controls::Command,
};
use gpui::VisualTestContext;

const BINDINGS: &str = include_str!("../../../../config-gpui.example.toml");
const URL: &str = "https://example.test/guide";

fn bindings(source: &str) -> LinkBindings {
    let source: toml::Table = toml::from_str(source).unwrap();
    let chat: ChatConfig = source["chat"].clone().try_into().unwrap();
    chat.link_bindings
}

fn click_link(cx: &mut VisualTestContext, modifiers: Modifiers) {
    let prose = cx.debug_bounds("chat-prose").unwrap();
    cx.simulate_click(point(prose.origin.x + px(8.), prose.center().y), modifiers);
    cx.run_until_parked();
}

fn check_split(cx: &mut TestAppContext, start_with_split: bool) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| {
        view.config.chat.link_bindings = bindings(BINDINGS);
    });
    let program = Program::new();
    let _stream = overlay::attach_with(
        &view,
        &program,
        snapshot(
            cursor(1, 0),
            vec![agent(1, &format!("[Read the guide]({URL})"))],
        ),
        cx,
    );
    if start_with_split {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(Command::SplitEditor, window, cx)
            });
        });
        overlay::poll(&view, &program, cx);
    }
    for count in 1..=2 {
        click_link(
            cx,
            Modifiers {
                alt: true,
                ..Modifiers::default()
            },
        );
        overlay::poll(&view, &program, cx);
        assert!(cx.opened_url().is_none());
        view.read_with(cx, |view, cx| {
            let [chat, browser] = view.group_slots()[..] else {
                panic!("one chat group and one browser group");
            };
            assert_eq!(view.group_shown(chat.id, cx), Shown::Terminal);
            let tabs = view.group_tabs(browser.id, cx);
            assert_eq!(
                tabs,
                (0..count)
                    .map(|id| Pick::Page(TabId::test(id)))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                view.group_shown(browser.id, cx),
                Shown::Page(TabId::test(count - 1))
            );
            let tab = cx.global::<Store>().get(TabId::test(count - 1)).unwrap();
            assert_eq!(
                tab.location,
                Some(Location::Web {
                    url: WebUrl::try_from(URL).unwrap()
                })
            );
        });
    }
    click_link(cx, Modifiers::default());
    assert_eq!(cx.opened_url().as_deref(), Some(URL));
}

#[gpui::test]
fn option_click_opens_a_split_beside_the_chat(cx: &mut TestAppContext) {
    check_split(cx, false);
}

#[gpui::test]
fn option_click_reuses_an_existing_split(cx: &mut TestAppContext) {
    check_split(cx, true);
}

#[gpui::test]
fn option_click_opens_a_web_link_in_a_chat_summary(cx: &mut TestAppContext) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| {
        view.config.chat.link_bindings = bindings(BINDINGS);
    });
    let program = Program::new();
    let mut transcript = Transcript::new("OpenCode");
    transcript.status = Status::Idle;
    transcript.entries = vec![agent(
        1,
        &format!(
            "## Objective\n- [Read the guide]({URL})\n## Work State\n### Active\n- (none)\n## Next Move\n1. (none)\n"
        ),
    )];
    let _stream = overlay::attach_with(
        &view,
        &program,
        ServerMessage::Snapshot {
            cursor: cursor(1, 0),
            transcript: Box::new(transcript),
        },
        cx,
    );
    let folded = cx.debug_bounds("chat-summary-1").unwrap();
    cx.simulate_click(folded.center(), Modifiers::default());
    overlay::poll(&view, &program, cx);
    let line = cx.debug_bounds("chat-summary-line-1").unwrap();
    cx.simulate_click(
        point(line.left() + px(36.), line.center().y),
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
    );
    view.read_with(cx, |view, _| assert_eq!(view.group_slots().len(), 2));
    assert!(cx.opened_url().is_none());
}

#[gpui::test]
fn a_rebound_click_runs_only_its_configured_browser_command(cx: &mut TestAppContext) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    let primary = if cfg!(target_os = "macos") {
        "cmd-click"
    } else {
        "ctrl-click"
    };
    view.update(cx, |view, _| {
        view.config.chat.link_bindings = bindings(&format!(
            r#"[chat.link_bindings]
alt-click = []
{primary} = ["new_browser_tab"]"#
        ));
    });
    let program = Program::new();
    let _stream = overlay::attach_with(
        &view,
        &program,
        snapshot(
            cursor(1, 0),
            vec![agent(1, &format!("[Read the guide]({URL})"))],
        ),
        cx,
    );
    click_link(
        cx,
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(cx.opened_url().as_deref(), Some(URL));
    click_link(cx, crate::keymap::secondary_key());
    view.read_with(cx, |view, cx| {
        let [group] = view.group_slots()[..] else {
            panic!("the binding did not ask for a split");
        };
        assert_eq!(view.group_shown(group.id, cx), Shown::Page(TabId::test(0)));
    });
}
