//! Local and remote inventories share the same Rust hashing and path rules.
//! Local scans run in-process on a cancellable worker thread; remote hosts run
//! `sheprd-remote-control call` over [`ShellLink`]. Only the selected local
//! folder's bytes travel.

use sheprd_client::{
    ConnectTarget, RemoteHost, SshLane,
    link::{
        self, LinkExt as _, ShellLink,
        ops::{SkillsInstall, SkillsScan},
    },
};
use sheprd_remote_control::skills;
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

#[cfg(test)]
pub(super) use sheprd_client::link::ops::SkillEntry as Skill;
pub(super) use sheprd_client::link::ops::{SkillFile, SkillInventory as Inventory};

/// Maximum concurrent local filesystem worker threads, including abandoned
/// ones still waiting on a stalled filesystem after their caller timed out.
const MAX_LOCAL_WORKERS: usize = 2;

static ACTIVE_LOCAL_WORKERS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    // keep-sorted start
    #[error("Invalid skill inventory")]
    Invalid,
    #[error(transparent)]
    Link(#[from] link::Error),
    #[error(transparent)]
    Local(#[from] skills::Error),
    #[error("Previous local skill read is still pending")]
    LocalBusy,
    #[error(transparent)]
    Sheprd(#[from] crate::Error),
    #[error(transparent)]
    Target(#[from] crate::teleport::Error),
    #[error("SSH target is no longer available")]
    Unavailable,
    // keep-sorted end
}

#[derive(Clone)]
pub(super) struct Change {
    /// The SSH target; `None` is this computer.
    pub target: Option<String>,
    pub label: String,
    pub name: String,
    pub source: Source,
    pub selected: bool,
}

/// Where a change's files come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// This computer's folder, over the copy reviewed there.
    Copy {
        digest: String,
        before: Option<String>,
    },
    /// Sheprd itself.
    Sheprd,
}

pub(super) type Files = BTreeMap<String, SkillFile>;

fn remote_link(target: &str, cancelled: Arc<AtomicBool>) -> ShellLink {
    ShellLink::remote(RemoteHost::Ssh(target.to_owned()))
        .with_lane(SshLane::Bulk)
        .with_cancel(cancelled)
}

struct WorkerSlot(&'static AtomicUsize);

impl WorkerSlot {
    fn try_acquire(counter: &'static AtomicUsize, limit: usize) -> Option<Self> {
        counter
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < limit).then_some(current + 1)
            })
            .ok()
            .map(|_| Self(counter))
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Runs local filesystem work on a dedicated, bounded thread so a stalled
/// network filesystem cannot block the page past its cancellation or 60s
/// deadline, and repeated retries cannot accumulate stuck threads.
pub(super) fn run_local_cancellable<T: Send + 'static>(
    cancelled: Arc<AtomicBool>,
    work: impl FnOnce(Arc<AtomicBool>) -> Result<T, skills::Error> + Send + 'static,
) -> Result<T, Error> {
    run_local_cancellable_in(&ACTIVE_LOCAL_WORKERS, MAX_LOCAL_WORKERS, cancelled, work)
}

pub(super) fn run_local_cancellable_in<T: Send + 'static>(
    counter: &'static AtomicUsize,
    limit: usize,
    cancelled: Arc<AtomicBool>,
    work: impl FnOnce(Arc<AtomicBool>) -> Result<T, skills::Error> + Send + 'static,
) -> Result<T, Error> {
    if cancelled.load(Ordering::Acquire) {
        return Err(Error::Local(skills::Error::Cancelled));
    }
    let slot = WorkerSlot::try_acquire(counter, limit).ok_or(Error::LocalBusy)?;
    let (tx, rx) = mpsc::sync_channel(1);
    let worker_cancel = cancelled.clone();
    std::thread::Builder::new()
        .name("sheprd-skills-local".into())
        .spawn(move || {
            let _slot = slot;
            let _ = tx.send(work(worker_cancel));
        })
        .map_err(|err| Error::Local(skills::Error::Io(err)))?;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => return Ok(result?),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if cancelled.load(Ordering::Acquire) {
                    return Err(Error::Local(skills::Error::Cancelled));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(Error::Local(skills::Error::Cancelled));
            }
        }
    }
}

pub(super) fn scan(target: Option<&str>, cancelled: Arc<AtomicBool>) -> Result<Inventory, Error> {
    let mut result = match target {
        None => {
            run_local_cancellable(cancelled, |flag| skills::scan_home_cancellable(true, &flag))?
        }
        Some(target) => remote_link(target, cancelled).call(&SkillsScan { local: false })?,
    };
    if result.skills.len() > skills::MAX_SKILLS
        || result.skills.iter().any(|(key, skill)| {
            !skills::valid_slug(key)
                || skill
                    .digest
                    .as_ref()
                    .is_some_and(|d| d.len() != 64 || !d.bytes().all(|c| c.is_ascii_hexdigit()))
                || target.is_some() && !skill.paths.is_empty()
        })
    {
        return Err(Error::Invalid);
    }
    result.system = crate::notifications::safe_text(&result.system, 28);
    result.arch = crate::notifications::safe_text(&result.arch, 28);
    result
        .missing
        .retain(|s| matches!(s.as_str(), "ffmpeg" | "ffprobe" | "rsync" | "Bloodshot")); // i18n: data
    result.missing.truncate(4);
    Ok(result)
}

pub(super) fn prepare(change: &Change, cancelled: Arc<AtomicBool>) -> Result<Files, Error> {
    let Source::Copy { digest, .. } = &change.source else {
        return Ok(Files::new());
    };
    let name = change.name.clone();
    let digest = digest.clone();
    run_local_cancellable(cancelled, move |flag| {
        skills::read_home_cancellable(&name, &digest, &flag)
    })
}

pub(super) fn install(
    change: &Change,
    files: Files,
    cancelled: Arc<AtomicBool>,
) -> Result<(), Error> {
    let Some(target) = &change.target else {
        let home = crate::config::home()?;
        let name = change.name.clone();
        run_local_cancellable(cancelled, move |flag| {
            Ok(crate::agent_skill::install_one(&home, &name, &flag))
        })??;
        return Ok(());
    };
    match &change.source {
        Source::Copy { digest, before } => {
            remote_link(target, cancelled).call(&SkillsInstall {
                name: change.name.clone(),
                digest: digest.clone(),
                before: before.clone(),
                files,
            })?;
        }
        Source::Sheprd => {
            let host = crate::teleport::Host::new(&ConnectTarget::Ssh {
                target: target.clone(),
                session: String::new(),
            })?;
            crate::remote_browser::install_skills(&host, &[change.name.as_str()], &cancelled)
                .map_err(crate::Error::RemoteAgentTools)?;
        }
    }
    Ok(())
}
