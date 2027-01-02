//! The `steps` and `steps-open` cases: an edit and a long command running at
//! once, for the working row, with every step in full in the second case.
//! Run them with `HERDR_TEST_RICH_CHAT_WORKING` set.

use sheprd_chat_protocol::{Entry, EntryId, EntryKind, Tool, ToolKind, ToolStatus};

fn step(id: u64, kind: ToolKind, location: &str, started_ms: u64, title: &str) -> Entry {
    Entry {
        id: EntryId(id),
        kind: EntryKind::Tool(Tool {
            call_id: format!("call-{id}"),
            content: Vec::new(),
            kind,
            locations: vec![location.into()],
            parent: None,
            started_ms: Some(started_ms),
            status: ToolStatus::InProgress,
            title: title.into(),
        }),
    }
}

pub(super) fn entries(now_ms: u64) -> Vec<Entry> {
    vec![
        Entry {
            id: EntryId(1),
            kind: EntryKind::User {
                guest: None,
                text: "Keep the purpose type private.".into(), // i18n: data
                files: 0,
                note: None,
            },
        },
        step(
            2,
            ToolKind::Execute,
            "/Users/me/worktrees/server", // i18n: data
            now_ms.saturating_sub(9_000),
            "`sed -i '' 's/^export type ElementAgentPurpose = /type ElementAgentPurpose = /' apps/server/src/element-agent/purpose.ts`", // i18n: data
        ),
        step(
            3,
            ToolKind::Edit,
            "/Users/me/worktrees/server/apps/server/src/element-agent/purpose.ts", // i18n: data
            now_ms.saturating_sub(4_000),
            "Edit apps/server/src/element-agent/purpose.ts", // i18n: data
        ),
    ]
}

/// A working turn with repeated file reads for the five-line activity pane.
pub(super) fn tool_pane() -> Vec<Entry> {
    let mut entries =
        vec![
        Entry {
            id: EntryId(1),
            kind: EntryKind::User {
                guest: None,
                text: "The subject spills into the date column. Can you fix it?".into(), // i18n: data
                files: 0, note: None,
            },
        },
        Entry {
            id: EntryId(2),
            kind: EntryKind::Agent {
                text: "I’ll check how the message list divides space between the subject and date.".into(), // i18n: data
            },
        },
    ];
    let now = super::super::now_ms();
    // Commands go through one shell tool, as Pi runs them, and group by
    // program; one failed and the newest still runs.
    let calls = [
        (ToolKind::Read, "app/main.luau", ToolStatus::Completed),
        (ToolKind::Read, "src/columns.rs", ToolStatus::Completed),
        (ToolKind::Search, "subject_width", ToolStatus::Completed),
        (
            ToolKind::Execute,
            "git status --short", // i18n: data
            ToolStatus::Completed,
        ),
        (ToolKind::Read, "app/style.luau", ToolStatus::Completed),
        (ToolKind::Execute, "cargo check", ToolStatus::Failed), // i18n: data
        (ToolKind::Edit, "app/main.luau", ToolStatus::Completed),
        (ToolKind::Execute, "git diff --stat", ToolStatus::Completed), // i18n: data
        (
            ToolKind::Execute,
            "cd /Users/me/worktrees/mail-columns && cargo test columns", // i18n: data
            ToolStatus::InProgress,
        ),
    ];
    let last = calls.len() - 1;
    for (i, (kind, target, status)) in calls.into_iter().enumerate() {
        let started = now.saturating_sub(if i == last { 14_000 } else { 0 });
        let mut entry = step(i as u64 + 3, kind, target, started, target);
        if let EntryKind::Tool(tool) = &mut entry.kind {
            tool.status = status;
            if kind == ToolKind::Execute {
                tool.locations.clear();
            }
        }
        entries.push(entry);
    }
    entries
}

/// Seeds a four-workspace sidebar and focused chat with long-running turns so
/// native screenshots show both the bottom red timer pill and unselected
/// sidebar alert rows alongside normal working and idle rows.
pub(super) fn seed_long_running(view: &mut crate::SheprdWindow) -> anyhow::Result<()> {
    use sheprd_chat_protocol::{EndpointId, Status, Transcript, Turn};
    use sheprd_client::protocol::{AgentStatus, ClientShellPane};

    let now = super::super::now_ms();
    view.sidebar_width = Some(260.);
    view.config.status_icons = crate::config::StatusIcons::Braille;

    let mut snapshot = crate::sidebar::layout_tests::snapshot(4);
    let specs = [
        ("agent forums", super::PANE, AgentStatus::Working, "t0"), // i18n: data
        (
            "ci-runner-loop",
            "long-running-bg",
            AgentStatus::Working,
            "t1",
        ), // i18n: data
        (
            "screencast",
            "long-running-fresh",
            AgentStatus::Working,
            "t2",
        ), // i18n: data
        ("main", "long-running-idle", AgentStatus::Idle, "t3"),    // i18n: data
    ];
    let tab_template = snapshot.tabs[0].clone();
    let agent_template = snapshot.agents[0].clone();
    snapshot.tabs.clear();
    snapshot.agents.clear();
    snapshot.panes.clear();
    for (idx, (label, pane_id, status, tab_id)) in specs.into_iter().enumerate() {
        let ws_id = format!("w{idx}");
        snapshot.workspaces[idx].label = label.into();
        snapshot.workspaces[idx].agent_status = status;
        let mut tab = tab_template.clone();
        tab.tab_id = tab_id.into();
        tab.workspace_id = ws_id.clone();
        tab.label = label.into();
        tab.agent_status = status;
        snapshot.tabs.push(tab);
        let mut agent = agent_template.clone();
        agent.pane_id = pane_id.into();
        agent.workspace_id = ws_id.clone();
        agent.tab_id = tab_id.into();
        agent.name = Some(label.into());
        agent.display_agent = Some("Codex".into()); // i18n: data
        agent.agent_status = status;
        agent.focused = idx == 0;
        snapshot.agents.push(agent);
        snapshot.panes.push(ClientShellPane {
            pane_id: pane_id.into(),
            workspace_id: ws_id,
            tab_id: tab_id.into(),
            label: Some(label.into()),
            cwd: None,
            foreground_cwd: None,
            focused: idx == 0,
            right_click_passthrough: false,
        });
    }
    snapshot.focused_workspace_id = Some("w0".into());
    snapshot.focused_tab_id = Some("t0".into());
    snapshot.focused_pane_id = Some(super::PANE.into());
    view.live.snapshot = Some(std::sync::Arc::new(snapshot));
    view.endpoints[0].live = view.live.clone();

    let attach =
        |view: &mut crate::SheprdWindow, pane_id: &str, elapsed_ms: u64, entries, beside: bool| {
            let target = super::Target {
                existing: None,
                pane_id: pane_id.into(),
                endpoint: EndpointId::random(),
                route: super::Route::Local,
                surface: super::Surface::Herdr,
            };
            let transcript = Transcript {
                agent: "Codex".into(), // i18n: data
                status: Status::Working,
                turn: Some(Turn {
                    started_ms: now.saturating_sub(elapsed_ms),
                    automated: false,
                    answered: false,
                }),
                entries,
                ..Transcript::default()
            };
            if beside {
                view.chats.preview_beside(target, transcript)
            } else {
                view.chats.preview(target, transcript)
            }
        };
    attach(
        view,
        super::PANE,
        (3 * 60 + 56) * 60_000,
        tool_pane(),
        false,
    )?;
    attach(view, "long-running-bg", 48 * 60_000, Vec::new(), true)?;
    attach(view, "long-running-fresh", 4 * 60_000, Vec::new(), true)?;
    Ok(())
}
