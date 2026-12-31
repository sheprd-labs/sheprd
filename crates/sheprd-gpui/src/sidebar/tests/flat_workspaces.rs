use super::*;
use crate::config::WorkspaceGroups;
use crate::sidebar::workspaces::{
    FolderStatuses, displayed_workspace_status, visible_workspace_rows,
};
use std::collections::HashSet;

#[test]
fn every_workspace_is_a_top_level_row_in_order() {
    let mut workspaces = crate::session_model::of_snapshot(&layout_tests::snapshot(4)).workspaces;
    for (workspace, (cwd, linked)) in workspaces.iter_mut().zip([
        ("/hub/repo", false),
        ("/trees/a", true),
        ("/hub/repo", false),
        ("/trees/a", true),
    ]) {
        workspace.cwd = cwd.into();
        workspace.worktree = Some(sheprd_session::Worktree {
            key: "/hub/repo/.git".into(),
            label: "repo".into(),
            linked,
        });
    }
    let flat = WorkspaceGroups {
        flat: true,
        ..WorkspaceGroups::default()
    };
    let folded = HashSet::from(["/hub/repo/.git".to_owned()]);
    assert_eq!(
        visible_workspace_rows(&workspaces, &folded, &flat),
        (0..4).map(|index| (index, 0, None)).collect::<Vec<_>>()
    );
}

#[test]
fn a_row_never_shows_the_status_of_a_group_it_no_longer_folds() {
    let mut workspaces = crate::session_model::of_snapshot(&layout_tests::snapshot(4)).workspaces;
    for (workspace, (cwd, key, linked)) in workspaces.iter_mut().zip([
        ("/hub", "/hub/.git", false),
        ("/trees/a", "/hub/.git", true),
        ("/hub/one", "/hub/one/.git", false),
        ("/hub/two", "/hub/two/.git", false),
    ]) {
        workspace.cwd = cwd.into();
        workspace.status = AgentStatus::Idle;
        workspace.worktree = Some(sheprd_session::Worktree {
            key: key.into(),
            label: "repo".into(),
            linked,
        });
    }
    workspaces[1].status = AgentStatus::Blocked;
    for fold in ["/hub/.git", "folder:/hub"] {
        let folded = HashSet::from([fold.to_owned()]);
        for (flat, expected) in [(false, AgentStatus::Blocked), (true, AgentStatus::Idle)] {
            let groups = WorkspaceGroups {
                flat,
                ..WorkspaceGroups::default()
            };
            let statuses = FolderStatuses::of(&workspaces, &folded, &groups);
            assert_eq!(
                displayed_workspace_status(&workspaces, &workspaces[0], &folded, &statuses),
                expected,
                "{fold}, flat: {flat}"
            );
        }
    }
}
