use crate::{
    agent_skill::{NAMES, host as skills},
    remote_browser::install::{REMOVE_SHIM_SCRIPT, SHIM, SHIM_COMMAND, SHIM_SCRIPT},
};
use std::{
    io::Write as _,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

/// Runs a script as SSH would, in `home`, with `input` on stdin, and returns
/// whether it worked and what it printed.
fn output(script: &str, home: &Path, input: &str) -> (bool, String) {
    let mut child = Command::new("/bin/sh")
        .args(["-c", script])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // A script that keeps the user's own file exits without reading its
    // input, as run_script allows; the write then races that exit.
    match child.stdin.take().unwrap().write_all(input.as_bytes()) {
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
        written => written.unwrap(),
    }
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    (output.status.success(), text)
}

fn run(script: &str, home: &Path, input: &str) {
    assert!(output(script, home, input).0);
}

fn bundle() -> String {
    skills::bundle(&NAMES, SHIM_COMMAND, &skills::Programs::default())
}

fn lacking(home: &Path) -> bool {
    !output(&skills::survey_script(), home, "").1.is_empty()
}

#[test]
fn the_shim_is_written_executable_and_a_users_own_file_is_kept() {
    let home = tempfile::tempdir().unwrap();
    let shim = home.path().join(".local/state/herdr/gpui/bin/herdr-gpui");
    run(SHIM_SCRIPT, home.path(), SHIM);
    assert_eq!(std::fs::read_to_string(&shim).unwrap(), SHIM);
    let mode = std::fs::metadata(&shim).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
    // A newer shim replaces the managed one.
    let newer = format!("{SHIM}# newer\n");
    run(SHIM_SCRIPT, home.path(), &newer);
    assert_eq!(std::fs::read_to_string(&shim).unwrap(), newer);
    // No temporary file is left behind.
    assert_eq!(
        std::fs::read_dir(shim.parent().unwrap()).unwrap().count(),
        1
    );

    std::fs::write(&shim, "#!/bin/sh\necho mine\n").unwrap();
    run(SHIM_SCRIPT, home.path(), SHIM);
    assert_eq!(
        std::fs::read_to_string(&shim).unwrap(),
        "#!/bin/sh\necho mine\n"
    );
}

#[test]
fn a_bare_host_gets_every_skill_with_the_files_beside_them() {
    // Spaces in the home folder, as macOS allows.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("a home");
    std::fs::create_dir(&home).unwrap();
    assert!(lacking(&home));
    let install = || output(&skills::install_script(&NAMES), &home, &bundle());
    let (worked, report) = install();
    assert!(worked && report.contains(skills::ADDED));
    assert!(!lacking(&home));
    // Updating what is there adds nothing to tell the user about.
    assert_eq!(install(), (true, String::new()));
    assert!(!home.join(".claude").exists());
    assert!(!home.join(".gemini").exists());

    // Exactly what installing on this computer writes, byte for byte.
    let shared = home.join(".agents/skills");
    let read = |path: &str| std::fs::read_to_string(shared.join(path)).unwrap();
    assert_eq!(
        read("herdr-gpui-browser/SKILL.md"),
        crate::agent_skill::text_naming(SHIM_COMMAND)
    );
    assert_eq!(
        read("herdr-mods/SKILL.md"),
        crate::agent_skill::mods_text(None)
    );
    assert_eq!(
        read("herdr-automations/SKILL.md"),
        crate::agent_skill::automations_text(None)
    );
    assert_eq!(
        read("sheprd-review-services/SKILL.md"),
        crate::agent_skill::review_services_text(None)
    );
    assert_eq!(
        read("sheprd-review-services/examples/minimal_server.py"),
        include_str!("../../../../../skills/sheprd-review-services/examples/minimal_server.py")
    );

    run(&skills::remove_script(), &home, "");
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0);
}

#[test]
fn claude_and_antigravity_read_their_own_directories() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    run(&skills::install_script(&NAMES), home, &bundle());
    std::fs::create_dir(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();
    assert!(lacking(home), "an agent added later lacks them");
    run(&skills::install_script(&NAMES), home, &bundle());
    assert!(!lacking(home));
    for root in [".agents", ".claude", ".gemini/config"] {
        for name in NAMES {
            let file = home.join(root).join("skills").join(name).join("SKILL.md");
            assert!(file.is_file(), "{}", file.display());
        }
    }
}

#[test]
fn a_users_own_skill_stays_and_one_skill_installs_alone() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let own = home.join(".agents/skills/herdr-gpui-browser/SKILL.md");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "my own skill").unwrap();
    let one = ["herdr-mods"];
    let input = skills::bundle(&one, SHIM_COMMAND, &skills::Programs::default());
    run(&skills::install_script(&one), home, &input);
    let installed = std::fs::read_dir(home.join(".agents/skills")).unwrap();
    assert_eq!(installed.count(), 2);

    run(&skills::install_script(&NAMES), home, &bundle());
    run(SHIM_SCRIPT, home, SHIM);
    let remove = format!("{REMOVE_SHIM_SCRIPT}{}", skills::remove_script());
    run(&remove, home, "");
    let shim = home.join(".local/state/herdr/gpui/bin/herdr-gpui");
    assert!(!shim.exists());
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "my own skill");
    // Nothing to remove is not a failure.
    run(&remove, home, "");
}

#[test]
fn a_cut_off_transfer_installs_nothing() {
    let home = tempfile::tempdir().unwrap();
    let bundle = bundle();
    let half = &bundle[..bundle.len() / 2];
    assert!(!output(&skills::install_script(&NAMES), home.path(), half).0);
    assert!(!home.path().join(".agents").exists());
}

#[test]
fn the_skills_name_the_hosts_own_programs_only_by_plain_paths() {
    let programs =
        skills::programs("app\t/opt/it's here/sheprd\nautomate\t/opt/bin/sheprd-automate\nnoise\n");
    let bundle = skills::bundle(&NAMES, SHIM_COMMAND, &programs);
    assert!(bundle.contains(r"'/opt/it'\''s here/sheprd' mod check"));
    assert!(bundle.contains("/opt/bin/sheprd-automate check FILE"));
    assert!(bundle.contains(&format!("{SHIM_COMMAND} browser open")));
    for bad in ["app\tsheprd\n", "app\t/opt/a\u{1b}[0m\n"] {
        assert_eq!(skills::programs(bad), skills::Programs::default());
    }

    let home = tempfile::tempdir().unwrap();
    let app = home.path().join(".local/bin/sheprd");
    std::fs::create_dir_all(app.parent().unwrap()).unwrap();
    std::fs::write(&app, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (worked, report) = output(&skills::programs_script(), home.path(), "");
    assert!(worked);
    assert!(
        report.contains(&format!("app\t{}\n", app.display())),
        "{report}"
    );
}
