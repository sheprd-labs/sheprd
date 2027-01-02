#![allow(clippy::unwrap_used)]
use super::*;
use std::fs;

#[cfg(unix)]
#[test]
fn the_windows_place_is_in_moonframes_state_folder() {
    let home = |name: &str| (name == "HOME").then(|| "/home/me".into());
    assert_eq!(
        window_file(&[], home),
        Some("/home/me/.local/state/sheprd/window.json".into())
    );
    assert_eq!(window_file(&[], |_| None), None);
    // Nor does a second window that outlives the first replace the place there.
    for args in [&[NO_USER][..], &[NO_USER, LAYOUT_RECOVERY]] {
        let args: Vec<OsString> = args.iter().map(Into::into).collect();
        assert_eq!(window_file(&args, home), None);
    }
}

#[test]
fn only_a_copy_the_shell_is_built_from_is_worth_a_check() {
    let folder = tempfile::tempdir().unwrap();
    assert!(!shell_changed(folder.path()));
    // Every settings folder, and a mod costs only its own place.
    fs::write(folder.path().join("config-gpui.local.toml"), "").unwrap();
    fs::create_dir_all(folder.path().join("mods/status")).unwrap();
    assert!(!shell_changed(folder.path()));
    fs::write(folder.path().join("main.luau"), "").unwrap();
    assert!(shell_changed(folder.path()));
    fs::remove_file(folder.path().join("main.luau")).unwrap();
    fs::create_dir(folder.path().join("components")).unwrap();
    assert!(shell_changed(folder.path()));
}

/// What `sheprd --check` printed for each kind of broken copy.
#[test]
fn a_shell_that_cannot_be_drawn_is_told_from_one_the_shipped_file_replaces() {
    let draws_nothing = "shell: view: runtime error: shell:1: boom\nstack traceback:\n\t[C]: in ?\n\t[C]: in function 'error'\n\tshell:1: in function 'view'\n";
    assert_eq!(
        shell_problem(draws_nothing).as_deref(),
        Some("view: runtime error: shell:1: boom")
    );
    let component = "shell: syntax error: components/split-tree:1: Expected identifier when parsing variable name, got '='\nstack traceback:\n\t[C]: in ?\n\tshell:10: in function <shell:1>\n\nsplit-tree.luau: syntax error: components/split-tree:1\n";
    assert!(shell_problem(component).is_some());

    let shipped = "shell: /c/sheprd/main.luau: syntax error: shell:1: Expected identifier (showing /k/app/main.luau until it loads)\n";
    assert_eq!(shell_problem(shipped), None);
    let init = "shell: /c/sheprd/main.luau: init: runtime error: shell:1: x\nstack traceback:\n\t[C]: in ?\n\tshell:1: in function 'init' (showing /k/app/main.luau until it loads)\n";
    assert_eq!(shell_problem(init), None);
    // Another file's note says nothing of the shell.
    let both =
        format!("{draws_nothing}status: /c/x.luau: bad (showing /k/x.luau until it loads)\n");
    assert!(shell_problem(&both).is_some());
    assert_eq!(shell_problem("status: view: runtime error: m\n"), None);
    assert_eq!(shell_problem(""), None);
}

#[cfg(unix)]
#[test]
fn a_check_that_never_ends_holds_the_launch_no_longer_than_its_wait() {
    let start = |script: &str| {
        sheprd_client::new_command("/bin/sh")
            .args(["-c", script])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let said = finish(start("echo 'shell: no' >&2"), Duration::from_secs(20)).unwrap();
    assert_eq!(said.as_deref(), Some("shell: no\n"));
    let asked = Instant::now();
    let stuck = finish(start("exec sleep 30"), Duration::from_millis(50)).unwrap();
    assert_eq!(stuck, None);
    assert!(asked.elapsed() < Duration::from_secs(20));
}

#[test]
fn only_a_launch_that_could_not_draw_the_copies_says_so() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("main.luau"), "").unwrap();
    let says = |args: &[&str]| {
        let args: Vec<OsString> = args.iter().map(Into::into).collect();
        recovered_from(&args, Some(folder.path().to_owned())).is_some()
    };
    assert!(says(&["--no-user", "--layout-recovery"]));
    // The person left them out, and nothing may be wrong with them.
    assert!(!says(&["--no-user"]));
    assert!(!says(&["--new-instance"]));
    assert!(!says(&[]));
    // Already without them: never checked or started again.
    assert!(relaunch_without_copies(&[NO_USER.into()]).is_none());
}
