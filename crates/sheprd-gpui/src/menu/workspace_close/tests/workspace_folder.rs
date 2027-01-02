//! A workspace Herdr keeps no worktree record for, such as one opened with
//! `herdr workspace create --cwd`, is checked in its own folder.
#![allow(clippy::unwrap_used)]

use super::*;
use gpui::TestAppContext;

fn git(folder: &Path, args: &[&str]) {
    let result = std::process::Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Test"])
        .args(["-c", "user.email=test@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// A snapshot whose first workspace is open on `folder`, without a record.
fn snapshot(folder: &Path) -> ClientShellSnapshot {
    let mut snapshot = crate::sidebar::layout_tests::snapshot(1);
    snapshot.workspaces[0].worktree = None;
    snapshot.workspaces[0].new_workspace_cwd = folder.to_str().unwrap().into();
    snapshot
}

/// What closing a workspace on `folder` finds: dirty, unpushed, unknown.
fn check(folder: &Path, cx: &mut TestAppContext) -> (bool, bool, bool) {
    let snapshot = snapshot(folder);
    let target = WorkspaceTarget::new(&snapshot, &snapshot.workspaces[0]);
    let mut check = cx.update(|cx| CloseCheck::start(&snapshot, &target, true, cx));
    cx.run_until_parked();
    assert!(check.poll());
    let report = check.report.as_ref().unwrap();
    (report.dirty, report.unpushed, report.unknown)
}

#[gpui::test]
fn the_folder_is_checked_on_a_branch_or_a_detached_head(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    git(folder, &["init", "--quiet", "-b", "test"]);
    git(folder, &["commit", "--allow-empty", "-m", "published"]);
    git(folder, &["update-ref", "refs/remotes/origin/test", "HEAD"]);
    assert_eq!(check(folder, cx), (false, false, false));

    git(folder, &["checkout", "--quiet", "--detach"]);
    assert_eq!(check(folder, cx), (false, false, false));

    git(folder, &["commit", "--allow-empty", "-m", "unpublished"]);
    assert_eq!(check(folder, cx), (false, true, false));

    std::fs::write(folder.join("untracked"), "work").unwrap();
    assert_eq!(check(folder, cx), (true, true, false));
}

#[test]
fn moving_to_another_folder_outdates_the_check() {
    let mut snapshot = snapshot(Path::new("/code/checked"));
    let target = WorkspaceTarget::new(&snapshot, &snapshot.workspaces[0]);
    let check = CloseCheck::fixture(&snapshot, &target, Some(Report::default()));
    assert!(check.current(&snapshot, &target));
    snapshot.workspaces[0].new_workspace_cwd = "/code/other".into();
    assert!(!check.current(&snapshot, &target));
}
