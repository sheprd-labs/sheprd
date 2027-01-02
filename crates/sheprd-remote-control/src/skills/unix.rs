//! Unix implementation of `~/.agents/skills` scanning, bundling, and atomic
//! installation using FD-relative `openat`/`statat`/`flock` without following
//! symlinks.

use super::{
    Capacity, Error, MANAGED_MARKER, MAX_DIR_ENTRIES, MAX_ENTRIES, MAX_FILES, MAX_SKILLS,
    SKILL_BYTE_LIMIT, SkillEntry, SkillFile, SkillInventory, SkillsInstall, valid_path, valid_slug,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use rustix::{
    fd::{AsFd, BorrowedFd, OwnedFd},
    fs::{
        AtFlags, Dir, FileType, FlockOperation, Mode, OFlags, flock, fstat, open, openat, statat,
    },
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::ffi::OsStrExt,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MOUNT_BACKUP_NAME: &str = ".sheprd-backups";

#[derive(Clone)]
struct Layout {
    home: PathBuf,
    root: PathBuf,
    backups: PathBuf,
    mount_backups: PathBuf,
}

impl Layout {
    fn new(home: &Path) -> Self {
        let agents = home.join(".agents");
        let root = agents.join("skills");
        let backups = agents.join(MOUNT_BACKUP_NAME);
        let mount_backups = root.join(MOUNT_BACKUP_NAME);
        Self {
            home: home.to_path_buf(),
            root,
            backups,
            mount_backups,
        }
    }
}

#[cfg(test)]
pub(super) type BeforePublish<'a> = &'a dyn Fn(&Path, &Path) -> PublishAction;
#[cfg(test)]
pub(super) type VerifyBackup<'a> = &'a dyn Fn(&Path) -> Result<String, Error>;

#[cfg(test)]
#[derive(Default)]
pub(super) struct Hooks<'a> {
    pub backups_override: Option<&'a Path>,
    pub before_publish: Option<BeforePublish<'a>>,
    pub verify_backup: Option<VerifyBackup<'a>>,
}

#[cfg(test)]
pub(super) enum PublishAction {
    Proceed,
    Fail(Error),
    /// Simulates a sudden process termination right before the final rename:
    /// skips rollback and leaves the `.incoming-*` stage behind.
    SimulateCrash,
}

fn directory(path: &Path, create: bool) -> Result<(), Error> {
    if create {
        match DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_symlink() && meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err(Error::NotDirectory),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn entries(parent: BorrowedFd<'_>, maximum: usize) -> Result<Vec<OsString>, Error> {
    let dir_fd = openat(
        parent,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let dir = Dir::new(dir_fd).map_err(io::Error::from)?;
    let mut names = Vec::new();
    for entry in dir {
        let entry = entry.map_err(io::Error::from)?;
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        if names.len() >= maximum {
            return Err(Error::TooManyEntries);
        }
        names.push(OsStr::from_bytes(bytes).to_os_string());
    }
    names.sort();
    Ok(names)
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

struct WalkState<'a> {
    budget: &'a mut Capacity,
    files: BTreeMap<String, Option<SkillFile>>,
    remaining: u64,
    slots: usize,
    managed: bool,
    hasher: Sha256,
    source: bool,
    collect: bool,
    measure: bool,
    cancelled: &'a AtomicBool,
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), Error> {
    if cancelled.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

fn walk_dir(parent: BorrowedFd<'_>, prefix: &str, state: &mut WalkState<'_>) -> Result<(), Error> {
    check_cancelled(state.cancelled)?;
    let mut count = 0usize;
    for os_name in entries(parent, MAX_DIR_ENTRIES)? {
        check_cancelled(state.cancelled)?;
        let name = os_name.to_str().ok_or(Error::InvalidPath)?;
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}{name}")
        };
        if state.source && matches!(relative.as_str(), ".installed-by-app" | ".DS_Store") {
            continue;
        }
        valid_path(&relative)?;
        if state.slots == 0 || state.files.len() >= MAX_FILES {
            return Err(Error::TooManyFiles);
        }
        state.slots -= 1;
        state.budget.charge(0, 1)?;
        let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
        let file_type = FileType::from_raw_mode(stat.st_mode);
        let is_dir = file_type == FileType::Directory;
        if !is_dir && file_type != FileType::RegularFile {
            return Err(Error::LinkOrSpecial);
        }
        let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        if is_dir {
            flags |= OFlags::DIRECTORY;
        }
        let fd = openat(parent, name, flags, Mode::empty()).map_err(io::Error::from)?;
        count += 1;
        if is_dir {
            walk_dir(fd.as_fd(), &format!("{relative}/"), state)?;
            continue;
        }
        let info = fstat(&fd).map_err(io::Error::from)?;
        if FileType::from_raw_mode(info.st_mode) != FileType::RegularFile || info.st_nlink != 1 {
            return Err(Error::LinkedFile);
        }
        let size = u64::try_from(info.st_size).map_err(|_| Error::SizeLimit)?;
        if size > state.remaining {
            return Err(Error::SizeLimit);
        }
        if state.measure {
            state.budget.charge(size, 0)?;
            state.remaining -= size;
            state.files.insert(relative, None);
            continue;
        }
        let cap = state.remaining.min(state.budget.bytes).saturating_add(1);
        let mut data = Vec::new();
        File::from(fd).take(cap).read_to_end(&mut data)?;
        let len = data.len() as u64;
        state.budget.charge(len, 0)?;
        state.remaining = state.remaining.checked_sub(len).ok_or(Error::SizeLimit)?;
        if relative == "SKILL.md"
            && data
                .windows(MANAGED_MARKER.len())
                .any(|window| window == MANAGED_MARKER)
        {
            state.managed = true;
        }
        let executable = (info.st_mode & 0o111) != 0;
        state.hasher.update(relative.as_bytes());
        state.hasher.update([0u8, u8::from(executable)]);
        state.hasher.update(len.to_be_bytes());
        state.hasher.update(&data);
        let encoded = state.collect.then(|| SkillFile {
            executable,
            content: BASE64_STANDARD.encode(&data),
        });
        state.files.insert(relative, encoded);
    }
    if count == 0 {
        return Err(Error::EmptyDirectory);
    }
    Ok(())
}

pub(super) fn bundle(
    path: &Path,
    budget: &mut Capacity,
    source: bool,
    collect: bool,
    measure: bool,
) -> Result<(String, BTreeMap<String, Option<SkillFile>>), Error> {
    bundle_cancellable(
        path,
        budget,
        source,
        collect,
        measure,
        &AtomicBool::new(false),
    )
}

fn bundle_cancellable(
    path: &Path,
    budget: &mut Capacity,
    source: bool,
    collect: bool,
    measure: bool,
    cancelled: &AtomicBool,
) -> Result<(String, BTreeMap<String, Option<SkillFile>>), Error> {
    check_cancelled(cancelled)?;
    directory(path, false)?;
    let root_fd = open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let mut state = WalkState {
        budget,
        files: BTreeMap::new(),
        remaining: SKILL_BYTE_LIMIT,
        slots: MAX_ENTRIES,
        managed: false,
        hasher: Sha256::new(),
        source,
        collect,
        measure,
        cancelled,
    };
    walk_dir(root_fd.as_fd(), "", &mut state)?;
    if !state.files.contains_key("SKILL.md") {
        return Err(Error::MissingSkillMd);
    }
    if state.managed {
        return Err(Error::ManagedSkill);
    }
    let digest = hex_lower(&state.hasher.finalize());
    Ok((digest, state.files))
}

fn folders(root: &Path, replacing: Option<&str>) -> Result<Vec<(String, PathBuf)>, Error> {
    match fs::symlink_metadata(root) {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    }
    let root_fd = open(
        root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let raw_names = entries(root_fd.as_fd(), MAX_ENTRIES + 1).map_err(|err| match err {
        Error::TooManyEntries => Error::TooManyRootEntries,
        other => other,
    })?;
    let names: Vec<OsString> = raw_names
        .into_iter()
        .filter(|name| name != OsStr::new(MOUNT_BACKUP_NAME))
        .collect();
    if names.len() > MAX_ENTRIES {
        return Err(Error::TooManyRootEntries);
    }
    if let Some(target) = replacing
        && !names.iter().any(|name| name == OsStr::new(target))
        && names.len() >= MAX_ENTRIES
    {
        return Err(Error::TooManyRootEntries);
    }
    let mut count = usize::from(replacing.is_some());
    let mut selected = Vec::new();
    for os_name in names {
        let Some(name) = os_name.to_str() else {
            continue;
        };
        if replacing == Some(name) || !valid_slug(name) {
            continue;
        }
        let entry = root.join(name);
        let Ok(meta) = fs::symlink_metadata(&entry) else {
            continue;
        };
        if !(meta.file_type().is_symlink() || meta.file_type().is_dir()) {
            continue;
        }
        count += 1;
        if count > MAX_SKILLS {
            return Err(Error::TooManySkills);
        }
        selected.push((name.to_owned(), entry));
    }
    Ok(selected)
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
}

fn command_exists(command: &str) -> bool {
    let mut dirs = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.into_iter()
        .any(|dir| is_executable_file(&dir.join(command)))
}

fn inventory(
    layout: &Layout,
    local: bool,
    cancelled: &AtomicBool,
) -> Result<SkillInventory, Error> {
    let mut items = BTreeMap::new();
    let mut budget = Capacity::new();
    for (name, entry) in folders(&layout.root, None)? {
        check_cancelled(cancelled)?;
        match bundle_cancellable(&entry, &mut budget, local, false, false, cancelled) {
            Ok((digest, files)) => {
                let paths = if local {
                    files.into_keys().collect()
                } else {
                    Vec::new()
                };
                items.insert(
                    name,
                    SkillEntry {
                        digest: Some(digest),
                        paths,
                        managed: false,
                        partial: false,
                    },
                );
            }
            Err(err) if err.is_capacity() || matches!(err, Error::Cancelled) => return Err(err),
            Err(err) => {
                let managed = matches!(err, Error::ManagedSkill);
                let partial = managed
                    && !super::agent_roots(&layout.home)
                        .iter()
                        .all(|root| root.join("skills").join(&name).join("SKILL.md").is_file());
                items.insert(
                    name,
                    SkillEntry {
                        digest: None,
                        paths: Vec::new(),
                        managed,
                        partial,
                    },
                );
            }
        }
    }
    // Optional renderer checks use fixed names only. Never execute a skill or
    // interpret commands in an inventory or in third-party Markdown.
    let mut missing = Vec::new();
    for cmd in ["ffmpeg", "ffprobe", "rsync"] {
        if !command_exists(cmd) {
            missing.push(cmd.to_owned());
        }
    }
    let renderer = std::env::var_os("BLOODSHOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| layout.home.join("code/bloodshot"))
        .join("scripts/bloodshot");
    if !is_executable_file(&renderer) {
        missing.push("Bloodshot".to_owned());
    }
    let uname = rustix::system::uname();
    Ok(SkillInventory {
        system: uname.sysname().to_string_lossy().into_owned(),
        arch: uname.machine().to_string_lossy().into_owned(),
        missing,
        skills: items,
    })
}

fn check_recovery(layout: &Layout) -> Result<(), Error> {
    for backup_root in [&layout.backups, &layout.mount_backups] {
        let pending = backup_root.join(".pending");
        directory(backup_root, false)?;
        directory(&pending, false)?;
        if pending.exists() && fs::read_dir(&pending)?.next().is_some() {
            let rel = pending
                .strip_prefix(&layout.home)
                .unwrap_or(&pending)
                .to_string_lossy()
                .into_owned();
            return Err(Error::Interrupted { pending: rel });
        }
    }
    Ok(())
}

fn is_exdev(err: &io::Error) -> bool {
    err.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error())
}

fn preserve(layout: &Layout, destination: &Path, name: &str) -> Result<PathBuf, Error> {
    // The first rename itself records the unfinished transaction. A bind
    // mount may reject a rename even when both st_dev values are identical.
    for backup_root in [&layout.backups, &layout.mount_backups] {
        let pending = backup_root.join(".pending");
        directory(backup_root, true)?;
        directory(&pending, true)?;
        let backup = pending.join(name);
        match fs::rename(destination, &backup) {
            Ok(()) => return Ok(backup),
            Err(err) if backup_root == &layout.backups && is_exdev(&err) => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Err(Error::NotDirectory)
}

fn rollback_backup(backup: &Path, destination: &Path) {
    if fs::symlink_metadata(destination).is_err() {
        let _ = fs::rename(backup, destination);
        if let Some(pending) = backup.parent() {
            let _ = fs::remove_dir(pending);
        }
    }
}

fn publish(
    layout: &Layout,
    stage: &Path,
    destination: &Path,
    name: &str,
    before: Option<&str>,
    #[cfg(test)] hooks: &Hooks<'_>,
) -> Result<bool, Error> {
    let exists = fs::symlink_metadata(destination).is_ok();
    if exists != before.is_some() {
        return Err(Error::DestinationChanged);
    }
    let mut backup = None;
    if let Some(expected_before) = before {
        let mut check_budget = Capacity::new();
        let (actual, _) = bundle(destination, &mut check_budget, false, false, false)
            .map_err(|_| Error::DestinationChanged)?;
        if actual != expected_before {
            return Err(Error::DestinationChanged);
        }
        backup = Some(preserve(layout, destination, name)?);
    }
    let attempt = || -> Result<bool, Error> {
        if let (Some(backup_path), Some(expected_before)) = (backup.as_deref(), before) {
            let actual = {
                #[cfg(test)]
                {
                    if let Some(verify) = hooks.verify_backup {
                        verify(backup_path)?
                    } else {
                        let mut check_budget = Capacity::new();
                        bundle(backup_path, &mut check_budget, false, false, false)?.0
                    }
                }
                #[cfg(not(test))]
                {
                    let mut check_budget = Capacity::new();
                    bundle(backup_path, &mut check_budget, false, false, false)?.0
                }
            };
            if actual != expected_before {
                return Err(Error::DestinationChangedDuringInstall);
            }
        }
        if fs::symlink_metadata(destination).is_ok() {
            return Err(Error::DestinationChangedDuringInstall);
        }
        #[cfg(test)]
        if let Some(before_publish) = hooks.before_publish {
            match before_publish(stage, destination) {
                PublishAction::Proceed => {}
                PublishAction::Fail(err) => return Err(err),
                PublishAction::SimulateCrash => return Ok(true),
            }
        }
        fs::rename(stage, destination)?;
        if let Some(backup_path) = backup.as_deref()
            && let Some(backup_root) = backup_path.parent().and_then(Path::parent)
        {
            let final_dir = tempfile::Builder::new()
                .prefix(&format!("{name}-"))
                .tempdir_in(backup_root)?
                .keep();
            fs::rename(backup_path, final_dir.join(name))?;
        }
        Ok(false)
    };
    match attempt() {
        Ok(crashed) => Ok(crashed),
        Err(err) => {
            if let Some(backup_path) = backup.as_deref() {
                rollback_backup(backup_path, destination);
            }
            Err(err)
        }
    }
}

/// Holds a non-blocking `flock` on the skills root directory and explicitly
/// unlocks on drop so a concurrent `fork()` in another thread cannot keep the
/// lock alive until `exec` closes its inherited descriptor.
struct DirLock(OwnedFd);

impl DirLock {
    fn acquire(root: &Path, operation: FlockOperation) -> Result<Self, Error> {
        let fd = open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        flock(&fd, operation).map_err(io::Error::from)?;
        Ok(Self(fd))
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

pub(super) fn scan(
    home: &Path,
    local: bool,
    cancelled: &AtomicBool,
) -> Result<SkillInventory, Error> {
    check_cancelled(cancelled)?;
    let layout = Layout::new(home);
    if let Some(parent) = layout.root.parent() {
        directory(parent, false)?;
    }
    directory(&layout.root, false)?;
    if fs::symlink_metadata(&layout.root).is_err() {
        check_recovery(&layout)?;
        return inventory(&layout, local, cancelled);
    }
    let _lock = DirLock::acquire(&layout.root, FlockOperation::NonBlockingLockShared)?;
    check_recovery(&layout)?;
    inventory(&layout, local, cancelled)
}

pub(super) fn read(
    home: &Path,
    name: &str,
    digest: &str,
    cancelled: &AtomicBool,
) -> Result<BTreeMap<String, SkillFile>, Error> {
    check_cancelled(cancelled)?;
    if !valid_slug(name) {
        return Err(Error::InvalidName);
    }
    let layout = Layout::new(home);
    if let Some(parent) = layout.root.parent() {
        directory(parent, false)?;
    }
    directory(&layout.root, false)?;
    let mut budget = Capacity::new();
    let (actual, files) = bundle_cancellable(
        &layout.root.join(name),
        &mut budget,
        true,
        true,
        false,
        cancelled,
    )?;
    if actual != digest {
        return Err(Error::SourceChanged);
    }
    files
        .into_iter()
        .map(|(path, file)| Ok((path, file.ok_or(Error::InvalidContent)?)))
        .collect()
}

pub(super) fn install(home: &Path, request: &SkillsInstall) -> Result<(), Error> {
    #[cfg(test)]
    {
        install_with_hooks(home, request, &Hooks::default())
    }
    #[cfg(not(test))]
    {
        install_inner(home, request)
    }
}

#[cfg(test)]
pub(super) fn install_with_hooks(
    home: &Path,
    request: &SkillsInstall,
    hooks: &Hooks<'_>,
) -> Result<(), Error> {
    let mut layout = Layout::new(home);
    if let Some(override_path) = hooks.backups_override {
        layout.backups = override_path.to_path_buf();
    }
    install_layout(&layout, request, hooks)
}

#[cfg(not(test))]
fn install_inner(home: &Path, request: &SkillsInstall) -> Result<(), Error> {
    let layout = Layout::new(home);
    install_layout(&layout, request)
}

fn install_layout(
    layout: &Layout,
    request: &SkillsInstall,
    #[cfg(test)] hooks: &Hooks<'_>,
) -> Result<(), Error> {
    if !valid_slug(&request.name) {
        return Err(Error::InvalidName);
    }
    if let Some(parent) = layout.root.parent() {
        directory(parent, true)?;
    }
    directory(&layout.root, true)?;
    let _lock = DirLock::acquire(&layout.root, FlockOperation::NonBlockingLockExclusive)?;
    check_recovery(layout)?;
    let mut budget = Capacity::new();
    for (_, entry) in folders(&layout.root, Some(&request.name))? {
        match bundle(&entry, &mut budget, false, false, true) {
            Ok(_) => {}
            Err(err) if err.is_capacity() => return Err(err),
            Err(_) => continue, // Same unsupported folders as inventory().
        }
    }
    // Stages stay on the skills mount, under the one reserved root entry.
    // Even a killed process cannot consume a slot needed to restore a skill.
    directory(&layout.mount_backups, true)?;
    let work = tempfile::Builder::new()
        .prefix(".incoming-")
        .tempdir_in(&layout.mount_backups)?;
    let stage = work.path().join(&request.name);
    DirBuilder::new().mode(0o700).create(&stage)?;
    if request.files.is_empty() || request.files.len() > MAX_FILES {
        return Err(Error::InvalidBundle);
    }
    for (rel_path, file) in &request.files {
        valid_path(rel_path)?;
        let bytes = BASE64_STANDARD
            .decode(&file.content)
            .map_err(|_| Error::InvalidContent)?;
        let target = stage.join(rel_path);
        if let Some(parent) = target.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let mode = if file.executable { 0o700 } else { 0o600 };
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&target)?;
        output.write_all(&bytes)?;
        fs::set_permissions(&target, Permissions::from_mode(mode))?;
    }
    let (digest, _) = bundle(&stage, &mut budget, false, false, false)?;
    if digest != request.digest {
        return Err(Error::InvalidContent);
    }
    let destination = layout.root.join(&request.name);
    let crashed = publish(
        layout,
        &stage,
        &destination,
        &request.name,
        request.before.as_deref(),
        #[cfg(test)]
        hooks,
    )?;
    #[cfg(test)]
    if crashed {
        let _ = work.keep();
        return Err(Error::Io(io::Error::other("simulated crash")));
    }
    let _ = crashed;
    Ok(())
}
