//! Local and remote inventories share the same Rust hashing and path rules.
//! Local scans run in-process; remote hosts run `sheprd-remote-control call`
//! over [`ShellLink`]. Only the selected local folder's bytes travel.

use sheprd_client::{
    RemoteHost, SshLane,
    link::{
        self, LinkExt as _, ShellLink,
        ops::{SkillsInstall, SkillsScan},
    },
};
use sheprd_remote_control::skills;
use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::AtomicBool},
};

#[cfg(test)]
pub(super) use sheprd_client::link::ops::SkillEntry as Skill;
pub(super) use sheprd_client::link::ops::{SkillFile, SkillInventory as Inventory};

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    // keep-sorted start
    #[error("Invalid skill inventory")]
    Invalid,
    #[error(transparent)]
    Link(#[from] link::Error),
    #[error(transparent)]
    Local(#[from] skills::Error),
    #[error("SSH target is no longer available")]
    Unavailable,
    // keep-sorted end
}

#[derive(Clone)]
pub(super) struct Change {
    pub target: String,
    pub name: String,
    pub digest: String,
    pub before: Option<String>,
    pub selected: bool,
}

pub(super) type Files = BTreeMap<String, SkillFile>;

fn remote_link(target: &str, cancelled: Arc<AtomicBool>) -> ShellLink {
    ShellLink::remote(RemoteHost::Ssh(target.to_owned()))
        .with_lane(SshLane::Bulk)
        .with_cancel(cancelled)
}

pub(super) fn scan(target: Option<&str>, cancelled: Arc<AtomicBool>) -> Result<Inventory, Error> {
    let mut result = match target {
        None => skills::scan_home(true)?,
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

pub(super) fn prepare(change: &Change) -> Result<Files, Error> {
    Ok(skills::read_home(&change.name, &change.digest)?)
}

pub(super) fn install(
    change: &Change,
    files: Files,
    cancelled: Arc<AtomicBool>,
) -> Result<(), Error> {
    remote_link(&change.target, cancelled).call(&SkillsInstall {
        name: change.name.clone(),
        digest: change.digest.clone(),
        before: change.before.clone(),
        files,
    })?;
    Ok(())
}
