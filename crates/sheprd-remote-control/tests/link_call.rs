//! A client's `Link` running operations through this build's own
//! `sheprd-remote-control call`, as it does on an SSH host.

#![cfg(all(feature = "server", any(target_os = "linux", target_os = "macos")))]
#![allow(clippy::unwrap_used)]

use sheprd_client::link::{Error, Link, LinkExt, RefusalKind, ShellLink, Via, ops::Capabilities};
use std::path::PathBuf;

fn link() -> ShellLink {
    ShellLink::local().with_program(PathBuf::from(env!("CARGO_BIN_EXE_sheprd-remote-control")))
}

#[test]
fn a_link_reads_what_this_host_can_do() {
    let known = link().call(&Capabilities {}).unwrap();
    assert!(
        known
            .operations
            .iter()
            .any(|name| name == "checkpoint.list")
    );
    assert_eq!(link().via(), Via::Local);
}

#[test]
fn an_operation_this_build_lacks_is_refused_as_unknown() {
    let reply = link()
        .call_raw(
            "files.read",
            b"{}",
            <Capabilities as sheprd_client::link::Operation>::LIMITS,
        )
        .unwrap();
    let text = String::from_utf8(reply).unwrap();
    assert!(text.contains("unknown_operation"), "{text}");
}

#[test]
fn a_typed_call_reads_the_refusal() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Unknown {}
    impl sheprd_client::link::Operation for Unknown {
        const NAME: &'static str = "made.up";
        const LIMITS: sheprd_client::link::CallLimits =
            <Capabilities as sheprd_client::link::Operation>::LIMITS;
        type Answer = ();
    }
    match link().call(&Unknown {}) {
        Err(Error::Refused(refusal)) => assert_eq!(refusal.kind, RefusalKind::UnknownOperation),
        other => panic!("{other:?}"),
    }
}

#[test]
fn capability_probes_skip_a_shadowing_executable_without_consuming_input() {
    use std::{fs, io::Write, os::unix::fs::symlink, process::Stdio};

    let home = tempfile::tempdir().unwrap();
    let old = home.path().join(".local/bin");
    let current = home.path().join("system bin");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir(&current).unwrap();
    let name = "sheprd-remote-control";
    symlink("/bin/echo", old.join(name)).unwrap();
    let binary = current.join(name);
    symlink(env!("CARGO_BIN_EXE_sheprd-remote-control"), &binary).unwrap();
    for find in [
        sheprd_client::find_remote_control!(@signing),
        sheprd_client::find_remote_control!(@skills),
        sheprd_client::find_remote_control!("fleet apply"),
        sheprd_client::find_remote_control!("relays --offer"),
    ] {
        let mut child = sheprd_client::new_command("/bin/sh")
            .args([
                "-c",
                &format!(r#"{find}printf '%s\n' "$program"; /bin/cat"#),
            ])
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", std::env::join_paths([&old, &current]).unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"request").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{}\nrequest", binary.display())
        );
    }
}

#[test]
fn skills_scan_and_install_round_trip_through_remote_control_call() {
    use sheprd_client::link::{
        Reply,
        ops::{SkillInventory, SkillsInstall, SkillsScan},
    };
    use std::{fs, io::Write, process::Stdio};

    let home = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let skill_dir = source.path().join(".agents/skills/demo-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(skill_dir.join("SKILL.md"), "# Demo\n").unwrap();

    let local_inv = sheprd_remote_control::skills::scan(source.path(), true).unwrap();
    let digest = local_inv.skills["demo-skill"].digest.clone().unwrap();
    let files = sheprd_remote_control::skills::read(source.path(), "demo-skill", &digest).unwrap();

    let run = |op: &str, payload: &[u8]| -> Vec<u8> {
        let mut child = sheprd_client::new_command(env!("CARGO_BIN_EXE_sheprd-remote-control"))
            .args(["call", op])
            .env("HOME", home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(payload).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };

    let scan_req = serde_json::to_vec(&SkillsScan { local: false }).unwrap();
    let Reply::Ok(before): Reply<SkillInventory> =
        serde_json::from_slice(&run("skills.scan", &scan_req)).unwrap()
    else {
        panic!("expected ok scan before install");
    };
    assert!(before.skills.is_empty());

    let install_req = serde_json::to_vec(&SkillsInstall {
        name: "demo-skill".into(),
        digest: digest.clone(),
        before: None,
        files,
    })
    .unwrap();
    let Reply::Ok(_): Reply<serde_json::Value> =
        serde_json::from_slice(&run("skills.install", &install_req)).unwrap()
    else {
        panic!("expected ok install");
    };

    let Reply::Ok(after): Reply<SkillInventory> =
        serde_json::from_slice(&run("skills.scan", &scan_req)).unwrap()
    else {
        panic!("expected ok scan after install");
    };
    assert_eq!(
        after.skills["demo-skill"].digest.as_deref(),
        Some(digest.as_str())
    );
    assert!(after.skills["demo-skill"].paths.is_empty());
}
