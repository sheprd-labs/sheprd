#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{fs, sync::atomic::AtomicBool};

use serde_json::json;

use super::{Tool, Workspace, clip, plan_change, run, title};

fn workspace() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, Workspace::new(root))
}

fn call(workspace: &Workspace, tool: Tool, args: serde_json::Value) -> super::Outcome {
    let change = plan_change(tool, workspace, &args).map(Result::unwrap);
    run(tool, workspace, &args, change, &AtomicBool::new(false))
}

#[test]
fn reads_numbered_lines_from_an_offset() {
    let (_dir, workspace) = workspace();
    fs::write(workspace.root().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let outcome = call(
        &workspace,
        Tool::Read,
        json!({"path": "a.txt", "offset": 2, "limit": 1}),
    );
    assert!(!outcome.failed);
    assert_eq!(outcome.output, "     2\ttwo\n[3 lines in all]\n");
    let missing = call(&workspace, Tool::Read, json!({"path": "nope"}));
    assert!(missing.failed);
}

#[test]
fn refuses_binary_files() {
    let (_dir, workspace) = workspace();
    fs::write(workspace.root().join("b.bin"), [0u8, 1, 2]).unwrap();
    assert!(call(&workspace, Tool::Read, json!({"path": "b.bin"})).failed);
}

#[test]
fn writes_new_files_in_new_folders() {
    let (_dir, workspace) = workspace();
    let args = json!({"path": "src/new.rs", "content": "fn main() {}\n"});
    let change = plan_change(Tool::Write, &workspace, &args)
        .unwrap()
        .unwrap();
    assert_eq!(change.old, None);
    let outcome = run(
        Tool::Write,
        &workspace,
        &args,
        Some(change),
        &AtomicBool::new(false),
    );
    assert_eq!(outcome.output, "Created src/new.rs.");
    assert_eq!(
        fs::read_to_string(workspace.root().join("src/new.rs")).unwrap(),
        "fn main() {}\n"
    );
}

#[test]
fn edits_a_unique_match_and_explains_ambiguity() {
    let (_dir, workspace) = workspace();
    let path = workspace.root().join("a.txt");
    fs::write(&path, "x = 1\ny = 1\n").unwrap();
    let ambiguous = json!({"path": "a.txt", "old_string": "= 1", "new_string": "= 2"});
    let refused = plan_change(Tool::Edit, &workspace, &ambiguous).unwrap();
    assert!(refused.unwrap_err().output.contains("matches 2 times"));
    let all =
        json!({"path": "a.txt", "old_string": "= 1", "new_string": "= 2", "replace_all": true});
    assert!(!call(&workspace, Tool::Edit, all).failed);
    assert_eq!(fs::read_to_string(&path).unwrap(), "x = 2\ny = 2\n");
    let unique = json!({"path": "a.txt", "old_string": "y = 2", "new_string": "y = 3"});
    let change = plan_change(Tool::Edit, &workspace, &unique)
        .unwrap()
        .unwrap();
    assert_eq!(change.old.as_deref(), Some("x = 2\ny = 2\n"));
    assert_eq!(change.new, "x = 2\ny = 3\n");
}

#[test]
fn an_edit_planned_before_the_file_changed_is_not_applied() {
    let (_dir, workspace) = workspace();
    let path = workspace.root().join("a.txt");
    fs::write(&path, "a\n").unwrap();
    let args = json!({"path": "a.txt", "old_string": "a", "new_string": "b"});
    let change = plan_change(Tool::Edit, &workspace, &args).unwrap().unwrap();
    fs::write(&path, "a\nz\n").unwrap();
    let outcome = run(
        Tool::Edit,
        &workspace,
        &args,
        Some(change),
        &AtomicBool::new(false),
    );
    assert!(outcome.failed);
    assert_eq!(fs::read_to_string(&path).unwrap(), "a\nz\n");
}

#[test]
fn finds_and_searches_files_skipping_ignored_ones() {
    let (_dir, workspace) = workspace();
    let root = workspace.root();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join(".gitignore"), "target/\n").unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
    fs::write(root.join("target/gen.rs"), "pub fn alpha() {}\n").unwrap();
    // `ignore` reads .gitignore only inside a repository.
    fs::create_dir_all(root.join(".git")).unwrap();
    let found = call(&workspace, Tool::Find, json!({"pattern": "**/*.rs"}));
    assert_eq!(found.output, "src/lib.rs");
    let matches = call(
        &workspace,
        Tool::Search,
        json!({"pattern": "fn alp", "glob": "*.rs"}),
    );
    assert_eq!(matches.output, "src/lib.rs:1: pub fn alpha() {}\n");
    let none = call(&workspace, Tool::Search, json!({"pattern": "zzz"}));
    assert_eq!(none.output, "No matches.");
    assert!(call(&workspace, Tool::Search, json!({"pattern": "("})).failed);
}

#[cfg(unix)]
#[test]
fn runs_commands_in_the_workspace_and_reports_failures() {
    let (_dir, workspace) = workspace();
    let ok = call(
        &workspace,
        Tool::Shell,
        json!({"command": "pwd; echo err >&2"}),
    );
    assert!(!ok.failed);
    assert!(ok.output.contains(&workspace.root().display().to_string()));
    assert!(ok.output.contains("err"));
    let failed = call(&workspace, Tool::Shell, json!({"command": "exit 3"}));
    assert!(failed.failed);
    assert!(failed.output.contains("[exit code 3]"));
    let slow = call(
        &workspace,
        Tool::Shell,
        json!({"command": "sleep 5", "timeout_seconds": 1}),
    );
    assert!(slow.output.contains("stopped after 1 seconds"));
}

#[cfg(unix)]
#[test]
fn a_command_that_leaves_something_running_still_returns() {
    let (_dir, workspace) = workspace();
    let started = std::time::Instant::now();
    let outcome = call(
        &workspace,
        Tool::Shell,
        json!({"command": "(sleep 30 &) ; echo started"}),
    );
    assert!(outcome.output.contains("started"));
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn paths_resolve_against_the_workspace() {
    let (_dir, workspace) = workspace();
    let inside = workspace.resolve("src/../a.rs");
    assert_eq!(inside, workspace.root().join("a.rs"));
    assert!(workspace.contains(&inside));
    assert!(!workspace.contains(&workspace.resolve("../outside.rs")));
}

#[test]
fn titles_name_what_a_call_does() {
    let (_dir, workspace) = workspace();
    assert_eq!(
        title(Tool::Edit, &workspace, &json!({"path": "src/a.rs"})),
        "Edit src/a.rs"
    );
    assert_eq!(
        title(Tool::Shell, &workspace, &json!({"command": "ls\npwd"})),
        "`ls` (+1 more)"
    );
}

#[test]
fn clipping_keeps_both_ends() {
    let text = "a".repeat(100) + &"b".repeat(100);
    let clipped = clip(&text, 20);
    assert!(clipped.starts_with("aaaaaaaaaa\n"));
    assert!(clipped.ends_with("\nbbbbbbbbbb"));
    assert_eq!(clip("short", 20), "short");
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_workspace_counts_as_outside() {
    let (_dir, workspace) = workspace();
    let elsewhere = tempfile::tempdir().unwrap();
    let root = workspace.root();
    std::os::unix::fs::symlink(elsewhere.path(), root.join("out")).unwrap();
    std::os::unix::fs::symlink(root.join("missing"), root.join("dangling")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    std::os::unix::fs::symlink(root.join("src"), root.join("alias")).unwrap();
    assert!(!workspace.contains(&workspace.resolve("out/secret.txt")));
    assert!(!workspace.contains(&workspace.resolve("out/new/dir/file.txt")));
    assert!(!workspace.contains(&workspace.resolve("dangling")));
    assert!(workspace.contains(&workspace.resolve("alias/lib.rs")));
    assert!(workspace.contains(&workspace.resolve("new/file.rs")));
    let args = json!({"path": "out/x.txt", "content": "x"});
    let change = plan_change(Tool::Write, &workspace, &args)
        .unwrap()
        .unwrap();
    assert!(!workspace.contains(&change.path));
}

#[cfg(unix)]
#[test]
fn a_write_whose_path_is_relinked_after_approval_is_refused() {
    let (_dir, workspace) = workspace();
    let elsewhere = tempfile::tempdir().unwrap();
    let root = workspace.root();
    fs::create_dir(root.join("dir")).unwrap();
    let args = json!({"path": "dir/x.txt", "content": "x"});
    let change = plan_change(Tool::Write, &workspace, &args)
        .unwrap()
        .unwrap();
    assert!(workspace.contains(&change.path));
    fs::remove_dir(root.join("dir")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), root.join("dir")).unwrap();
    let outcome = run(
        Tool::Write,
        &workspace,
        &args,
        Some(change),
        &AtomicBool::new(false),
    );
    assert!(outcome.failed);
    assert!(!elsewhere.path().join("x.txt").exists());
}

#[cfg(unix)]
#[test]
fn a_named_pipe_is_refused_without_waiting() {
    let (_dir, workspace) = workspace();
    let pipe = workspace.root().join("pipe");
    let made = sheprd_client::new_command("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    let outcome = call(&workspace, Tool::Read, json!({"path": "pipe"}));
    assert!(outcome.failed);
    assert!(outcome.output.contains("not a regular file"));
}
