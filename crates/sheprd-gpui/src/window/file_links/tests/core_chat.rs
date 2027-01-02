use super::*;
use crate::{browser::TabId, chat::core_pane, core_terminals::panes::Panes, terminal::RowLink};
use sheprd_backend::{RunState, TerminalId, TerminalInfo};
use sheprd_client::protocol::AgentStatus;

#[gpui::test]
fn a_core_chat_file_link_uses_its_terminal_id_and_folder(cx: &mut gpui::TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = window("notes.md", directory.path(), cx);
    let terminal = TerminalId::new("t1").unwrap();
    view.update(cx, |view, _| {
        view.core_terminals.show_for_test(
            TabId::test(1),
            Panes::single(terminal.clone()),
            false,
            vec![TerminalInfo {
                agent: AgentStatus::Unknown,
                cwd: Some(directory.path().to_owned()),
                foreground: None,
                id: terminal.clone(),
                labels: Default::default(),
                name: None,
                reporter: None,
                state: RunState::Running,
                title: None,
            }],
        );
        let link = view
            .file_link(PaneLink {
                pane_id: core_pane::key(&terminal),
                link: RowLink {
                    target: RowTarget::Path {
                        path: "notes.md".into(),
                        line: Some(12),
                        explicit: true,
                    },
                    row: 0,
                    columns: 0..0,
                    continued: Vec::new(),
                },
            })
            .unwrap();
        assert_eq!(link.pane_id, terminal.as_str());
        assert_eq!(link.resolve(None), Some(directory.path().join("notes.md")));
        assert_eq!(link.line, Some(12));
    });
}
