use super::{
    Capacity, Error, MANAGED_MARKER, SkillFile, SkillsInstall, install, read, scan,
    unix::{Hooks, PublishAction, bundle, install_with_hooks},
};
use std::{
    fs::{self, Permissions},
    io,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture {
    _temp: tempfile::TempDir,
    local: PathBuf,
    remote: PathBuf,
    src: PathBuf,
    dst: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("source home");
        let remote = temp.path().join("destination");
        fs::create_dir_all(&remote).unwrap();
        let rel = Path::new(".agents/skills/my-skill");
        let src = local.join(rel);
        let dst = remote.join(rel);
        fs::create_dir_all(src.join("scripts")).unwrap();
        fs::write(src.join("SKILL.md"), "v1").unwrap();
        fs::write(src.join("scripts/run"), [0x00u8, 0xff]).unwrap();
        fs::set_permissions(src.join("scripts/run"), Permissions::from_mode(0o700)).unwrap();
        Self {
            _temp: temp,
            local,
            remote,
            src,
            dst,
        }
    }

    fn plan(&self, before: Option<String>) -> SkillsInstall {
        let inv = scan(&self.local, true).unwrap();
        let digest = inv.skills["my-skill"].digest.clone().unwrap();
        let files = read(&self.local, "my-skill", &digest).unwrap();
        SkillsInstall {
            name: "my-skill".into(),
            digest,
            before,
            files,
        }
    }
}

fn find_backups(root: &Path, skill: &str) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return found;
    };
    for entry in entries.flatten() {
        let candidate = entry.path().join(skill).join("SKILL.md");
        if let Ok(text) = fs::read_to_string(candidate) {
            found.push(text);
        }
    }
    found
}

#[test]
fn install_update_preserves_bytes_mode_and_backup() {
    let fx = Fixture::new();
    fs::write(fx.src.join(".installed-by-app"), "machine specific").unwrap();
    let first = fx.plan(None);
    assert!(scan(&fx.remote, false).unwrap().skills.is_empty());
    assert!(!fx.remote.join(".agents").exists());
    install(&fx.remote, &first).unwrap();
    assert!(!fx.dst.join(".installed-by-app").exists());
    assert_ne!(
        fs::metadata(fx.dst.join("scripts/run"))
            .unwrap()
            .permissions()
            .mode()
            & 0o111,
        0
    );
    assert_eq!(fs::read(fx.dst.join("scripts/run")).unwrap(), [0x00, 0xff]);
    let remote_skill = &scan(&fx.remote, false).unwrap().skills["my-skill"];
    assert_eq!(remote_skill.digest.as_deref(), Some(first.digest.as_str()));
    assert!(remote_skill.paths.is_empty());
    fs::write(fx.src.join("SKILL.md"), "v2").unwrap();
    let second = fx.plan(Some(first.digest));
    install(&fx.remote, &second).unwrap();
    assert_eq!(fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(), "v2");
    assert_eq!(
        find_backups(&fx.remote.join(".agents/.sheprd-backups"), "my-skill"),
        vec!["v1"]
    );
}

#[test]
fn stage_is_inside_skills_and_does_not_count_toward_root_limit() {
    let fx = Fixture::new();
    let root = fx.dst.parent().unwrap();
    fs::create_dir_all(root).unwrap();
    for i in 0..1023 {
        fs::write(root.join(format!(".other-{i}")), "").unwrap();
    }
    let observed = AtomicUsize::new(0);
    let check_stage = |stage: &Path, dest: &Path| {
        assert_eq!(
            stage.parent().unwrap().parent().unwrap(),
            dest.parent().unwrap().join(".sheprd-backups")
        );
        observed.fetch_add(1, Ordering::Relaxed);
        PublishAction::Proceed
    };
    let hooks = Hooks {
        before_publish: Some(&check_stage),
        ..Hooks::default()
    };
    let first = fx.plan(None);
    let second = fx.plan(Some(first.digest.clone()));
    for plan in [first, second] {
        install_with_hooks(&fx.remote, &plan, &hooks).unwrap();
        assert_eq!(
            scan(&fx.remote, false).unwrap().skills["my-skill"]
                .digest
                .as_deref(),
            Some(plan.digest.as_str())
        );
    }
    assert_eq!(observed.load(Ordering::Relaxed), 2);
}

#[test]
fn mount_backup_blocks_retries_until_recovered() {
    let fx = Fixture::new();
    let pending = fx
        .dst
        .parent()
        .unwrap()
        .join(".sheprd-backups/.pending/my-skill");
    fs::create_dir_all(&pending).unwrap();
    fs::write(pending.join("SKILL.md"), "recover me").unwrap();
    let err = scan(&fx.remote, false).unwrap_err();
    assert!(
        err.to_string().contains("skills/.sheprd-backups/.pending"),
        "{err}"
    );
    assert!(install(&fx.remote, &fx.plan(None)).is_err());
    assert!(!fx.dst.exists());
    fs::rename(&pending, &fx.dst).unwrap();
    let keys: Vec<_> = scan(&fx.remote, false)
        .unwrap()
        .skills
        .into_keys()
        .collect();
    assert_eq!(keys, vec!["my-skill"]);
}

#[test]
fn replacement_across_real_filesystems() {
    let shm = Path::new("/dev/shm");
    if !shm.is_dir() {
        return;
    }
    let fx = Fixture::new();
    let other = tempfile::tempdir_in(shm).unwrap();
    if fs::metadata(other.path()).unwrap().dev() == fs::metadata(&fx.remote).unwrap().dev() {
        return;
    }
    let first = fx.plan(None);
    fs::write(fx.src.join("SKILL.md"), "v2").unwrap();
    let second = fx.plan(Some(first.digest.clone()));
    let hooks = Hooks {
        backups_override: Some(other.path()),
        ..Hooks::default()
    };
    install_with_hooks(&fx.remote, &first, &hooks).unwrap();
    install_with_hooks(&fx.remote, &second, &hooks).unwrap();
    assert_eq!(fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(), "v2");
    let backups = fx.dst.parent().unwrap().join(".sheprd-backups");
    assert_eq!(find_backups(&backups, "my-skill"), vec!["v1"]);
    assert_eq!(fs::read_dir(backups.join(".pending")).unwrap().count(), 0);
    let keys: Vec<_> = scan(&fx.remote, false)
        .unwrap()
        .skills
        .into_keys()
        .collect();
    assert_eq!(keys, vec!["my-skill"]);
}

#[test]
fn stale_source_destination_or_missing_refused() {
    let fx = Fixture::new();
    let first = fx.plan(None);
    install(&fx.remote, &first).unwrap();
    assert!(install(&fx.remote, &first).is_err());
    fs::set_permissions(fx.src.join("scripts/run"), Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        read(&fx.local, "my-skill", &first.digest),
        Err(Error::SourceChanged)
    ));
    fs::write(fx.dst.join("SKILL.md"), "host edit").unwrap();
    let update = fx.plan(Some(first.digest));
    assert!(matches!(
        install(&fx.remote, &update),
        Err(Error::DestinationChanged)
    ));
    assert_eq!(
        fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(),
        "host edit"
    );
}

#[test]
fn invalid_paths_and_hash_leave_no_partial_skill() {
    let fx = Fixture::new();
    for bad_path in [
        "../outside",
        "/tmp/invalid",
        ".env",
        "sub/.ssh/key",
        "file.key",
    ] {
        let mut plan = fx.plan(None);
        plan.files.insert(
            bad_path.into(),
            SkillFile {
                executable: false,
                content: "eA==".into(),
            },
        );
        assert!(install(&fx.remote, &plan).is_err(), "{bad_path}");
        assert!(!fx.dst.exists());
    }
    let mut plan = fx.plan(None);
    plan.files.insert(
        "SKILL.md".into(),
        SkillFile {
            executable: false,
            content: "eA==".into(),
        },
    );
    assert!(matches!(
        install(&fx.remote, &plan),
        Err(Error::InvalidContent)
    ));
    assert!(!fx.dst.exists());
    plan.name = "../outside".into();
    assert!(matches!(
        install(&fx.remote, &plan),
        Err(Error::InvalidName)
    ));
    assert!(!fx.remote.join(".agents/outside").exists());
}

#[test]
fn special_files_and_oversized_skills_are_blocked() {
    let fx = Fixture::new();
    let link = fx.src.join("ref");
    symlink(fx.src.join("SKILL.md"), &link).unwrap();
    assert!(
        scan(&fx.local, true).unwrap().skills["my-skill"]
            .digest
            .is_none()
    );
    fs::remove_file(&link).unwrap();
    fs::write(&link, vec![b'A'; 4 * 1024 * 1024 + 1]).unwrap();
    assert!(
        scan(&fx.local, true).unwrap().skills["my-skill"]
            .digest
            .is_none()
    );
    fs::remove_file(&link).unwrap();
    let status = sheprd_client::new_command("mkfifo")
        .arg(&link)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(
        scan(&fx.local, true).unwrap().skills["my-skill"]
            .digest
            .is_none()
    );
}

#[test]
fn refuses_linked_destination_root() {
    let fx = Fixture::new();
    symlink(fx.local.join(".agents"), fx.remote.join(".agents")).unwrap();
    assert!(matches!(
        install(&fx.remote, &fx.plan(None)),
        Err(Error::NotDirectory)
    ));
    assert_eq!(fs::read_to_string(fx.src.join("SKILL.md")).unwrap(), "v1");
}

#[test]
fn does_not_execute_scripts_or_follow_a_linked_skill() {
    let fx = Fixture::new();
    fs::write(
        fx.src.join("scripts/run"),
        "#!/bin/sh\ntouch \"$HOME/executed\"\n",
    )
    .unwrap();
    fs::create_dir_all(fx.dst.parent().unwrap()).unwrap();
    symlink(&fx.src, &fx.dst).unwrap();
    assert!(
        scan(&fx.remote, false).unwrap().skills["my-skill"]
            .digest
            .is_none()
    );
    assert!(install(&fx.remote, &fx.plan(None)).is_err());
    assert!(
        fs::symlink_metadata(&fx.dst)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(&fx.dst).unwrap();
    install(&fx.remote, &fx.plan(None)).unwrap();
    assert!(!fx.remote.join("executed").exists());
    assert!(!fx.local.join("executed").exists());
}

#[test]
fn interruption_before_publication_preserves_original_and_blocks_retry() {
    let fx = Fixture::new();
    let first = fx.plan(None);
    install(&fx.remote, &first).unwrap();
    fs::write(fx.src.join("SKILL.md"), "v2").unwrap();
    // Fill the root before the crash. Recovery must not need an extra slot.
    let root = fx.dst.parent().unwrap();
    for i in 0..1023 {
        fs::write(root.join(format!(".other-{i}")), "").unwrap();
    }
    let crash = |_: &Path, _: &Path| PublishAction::SimulateCrash;
    let hooks = Hooks {
        before_publish: Some(&crash),
        ..Hooks::default()
    };
    let update = fx.plan(Some(first.digest.clone()));
    assert!(install_with_hooks(&fx.remote, &update, &hooks).is_err());
    let saved = fx
        .remote
        .join(".agents/.sheprd-backups/.pending/my-skill/SKILL.md");
    assert_eq!(fs::read_to_string(&saved).unwrap(), "v1");
    assert!(matches!(
        scan(&fx.remote, false),
        Err(Error::Interrupted { .. })
    ));
    fs::create_dir(&fx.dst).unwrap();
    fs::write(fx.dst.join("SKILL.md"), "new host edit").unwrap();
    assert!(matches!(
        install(&fx.remote, &first),
        Err(Error::Interrupted { .. })
    ));
    assert_eq!(
        fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(),
        "new host edit"
    );
    assert_eq!(fs::read_to_string(&saved).unwrap(), "v1");
    // Preserve the intervening edit elsewhere, then perform documented recovery.
    fs::rename(&fx.dst, fx.remote.join("host-edit")).unwrap();
    fs::rename(saved.parent().unwrap(), &fx.dst).unwrap();
    assert_eq!(
        scan(&fx.remote, false).unwrap().skills["my-skill"]
            .digest
            .as_deref(),
        Some(first.digest.as_str())
    );
    install(&fx.remote, &fx.plan(Some(first.digest))).unwrap();
    assert_eq!(fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(), "v2");
    assert_eq!(
        fs::read_to_string(fx.remote.join("host-edit/SKILL.md")).unwrap(),
        "new host edit"
    );
}

#[test]
fn managed_skill_at_either_end_is_protected() {
    let fx = Fixture::new();
    let name = "herdr-gpui-browser";
    let src = fx.src.with_file_name(name);
    fs::rename(&fx.src, &src).unwrap();
    let marker = format!(
        "{}: managed -->",
        std::str::from_utf8(MANAGED_MARKER).unwrap()
    );
    fs::write(src.join("SKILL.md"), &marker).unwrap();
    let entry = scan(&fx.local, true).unwrap().skills[name].clone();
    assert!(entry.digest.is_none() && entry.managed && !entry.partial);
    // An agent that reads its own directory lacks it there.
    for (sign, root) in [
        (".claude", ".claude"),
        (".gemini/antigravity-cli", ".gemini/config"),
    ] {
        fs::create_dir_all(fx.local.join(sign)).unwrap();
        assert!(scan(&fx.local, true).unwrap().skills[name].partial);
        let copy = fx.local.join(root).join("skills").join(name);
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("SKILL.md"), &marker).unwrap();
        assert!(!scan(&fx.local, true).unwrap().skills[name].partial);
    }
    assert!(matches!(
        read(&fx.local, name, &"a".repeat(64)),
        Err(Error::ManagedSkill)
    ));
    fs::write(src.join("SKILL.md"), "user owned").unwrap();
    let entry = scan(&fx.local, true).unwrap().skills[name].clone();
    assert!(!entry.managed);
    let digest = entry.digest.unwrap();
    let files = read(&fx.local, name, &digest).unwrap();
    let mut plan = SkillsInstall {
        name: name.into(),
        digest: digest.clone(),
        before: None,
        files,
    };
    install(&fx.remote, &plan).unwrap();
    let target = fx.dst.with_file_name(name).join("SKILL.md");
    fs::write(&target, &marker).unwrap();
    assert!(
        scan(&fx.remote, false).unwrap().skills[name]
            .digest
            .is_none()
    );
    plan.before = Some(digest);
    assert!(install(&fx.remote, &plan).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), marker);
}

#[test]
fn folder_limit_is_identical_from_scan_to_replacement() {
    let fx = Fixture::new();
    // Three original entries, 204 five-entry branches and one extra file.
    for i in 0..204 {
        let folder = fx.src.join(i.to_string()).join("a/b/c");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("file"), "").unwrap();
    }
    fs::write(fx.src.join("last"), "").unwrap();
    let first = fx.plan(None);
    install(&fx.remote, &first).unwrap();
    install(&fx.remote, &fx.plan(Some(first.digest))).unwrap();
    fs::write(fx.src.join("overflow"), "").unwrap();
    assert!(
        scan(&fx.local, true).unwrap().skills["my-skill"]
            .digest
            .is_none()
    );
}

#[test]
fn replacement_at_capacity_and_rejected_extra_folder() {
    let fx = Fixture::new();
    let root = fx.dst.parent().unwrap();
    for i in 0..511 {
        let path = root.join(format!("skill-{i}"));
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("SKILL.md"), "").unwrap();
    }
    let first = fx.plan(None);
    install(&fx.remote, &first).unwrap();
    assert_eq!(scan(&fx.remote, false).unwrap().skills.len(), 512);
    install(&fx.remote, &fx.plan(Some(first.digest.clone()))).unwrap();
    let mut extra = first;
    extra.name = "extra".into();
    assert!(matches!(
        install(&fx.remote, &extra),
        Err(Error::TooManySkills)
    ));
    assert_eq!(scan(&fx.remote, false).unwrap().skills.len(), 512);
}

#[test]
fn aggregate_entry_boundary_in_both_passes() {
    let fx = Fixture::new();
    for measure in [false, true] {
        let mut budget = Capacity::new();
        assert_eq!(budget.entries, 16_384);
        budget.charge(0, 16_381).unwrap();
        bundle(&fx.src, &mut budget, false, false, measure).unwrap();
        assert_eq!(budget.entries, 0);
        assert!(matches!(
            bundle(&fx.src, &mut budget, false, false, measure),
            Err(Error::CapacityExceeded)
        ));
    }
}

#[test]
fn aggregate_bytes_are_not_a_blocked_skill() {
    let fx = Fixture::new();
    let root = fx.dst.parent().unwrap();
    for i in 0..16 {
        let path = root.join(format!("large-{i}"));
        fs::create_dir_all(&path).unwrap();
        let file = fs::File::create(path.join("SKILL.md")).unwrap();
        file.set_len(4 * 1024 * 1024).unwrap();
    }
    assert!(matches!(
        install(&fx.remote, &fx.plan(None)),
        Err(Error::CapacityExceeded)
    ));
    assert_eq!(scan(&fx.remote, false).unwrap().skills.len(), 16);
    fs::create_dir(&fx.dst).unwrap();
    fs::write(fx.dst.join("SKILL.md"), "v1").unwrap();
    assert!(matches!(
        scan(&fx.remote, false),
        Err(Error::CapacityExceeded)
    ));
}

#[test]
fn failed_replacement_restores_destination_and_cleans_staging() {
    let fx = Fixture::new();
    let first = fx.plan(None);
    install(&fx.remote, &first).unwrap();
    fs::write(fx.src.join("SKILL.md"), "v2").unwrap();
    let update = fx.plan(Some(first.digest));

    let incoming_left = || -> usize {
        fs::read_dir(fx.remote.join(".agents/skills/.sheprd-backups"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".incoming-"))
            .count()
    };

    // 1. Final verification on the moved backup fails after destination.rename(backup).
    let wrong_backup = |_: &Path| Ok("0".repeat(64));
    let hooks = Hooks {
        verify_backup: Some(&wrong_backup),
        ..Hooks::default()
    };
    let err = install_with_hooks(&fx.remote, &update, &hooks).unwrap_err();
    assert!(matches!(err, Error::DestinationChangedDuringInstall));
    assert!(fx.remote.join(".agents/.sheprd-backups").is_dir());
    assert_eq!(fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(), "v1");
    assert_eq!(incoming_left(), 0);
    assert_eq!(
        fs::read_dir(fx.remote.join(".agents/.sheprd-backups"))
            .unwrap()
            .count(),
        0
    );

    // 2. Moving staged replacement into place fails after destination.rename(backup).
    let fail_rename = |_: &Path, _: &Path| {
        PublishAction::Fail(Error::Io(io::Error::other("simulated rename failure")))
    };
    let hooks = Hooks {
        before_publish: Some(&fail_rename),
        ..Hooks::default()
    };
    let err = install_with_hooks(&fx.remote, &update, &hooks).unwrap_err();
    assert!(
        err.to_string().contains("simulated rename failure"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(fx.dst.join("SKILL.md")).unwrap(), "v1");
    assert_eq!(incoming_left(), 0);
    assert_eq!(
        fs::read_dir(fx.remote.join(".agents/.sheprd-backups"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn cancellable_scan_and_read_stop_when_cancelled() {
    use super::{read_cancellable, scan_cancellable};
    use std::sync::atomic::AtomicBool;

    let fx = Fixture::new();
    let digest = scan(&fx.local, true).unwrap().skills["my-skill"]
        .digest
        .clone()
        .unwrap();
    let cancelled = AtomicBool::new(true);
    assert!(matches!(
        scan_cancellable(&fx.local, true, &cancelled),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        read_cancellable(&fx.local, "my-skill", &digest, &cancelled),
        Err(Error::Cancelled)
    ));
}
