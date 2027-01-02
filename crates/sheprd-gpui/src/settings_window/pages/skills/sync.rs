//! Local and remote inventories share the same hashing and path rules.
//! Only the selected local folder's bytes ever travel to the destination.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sheprd_client::{ScriptHost, ScriptLimits, SshLane, run_script, shell_quote};
use std::{collections::BTreeMap, sync::atomic::AtomicBool, time::Duration};

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error(transparent)]
    Script(#[from] sheprd_client::Error),
    #[error(transparent)]
    Answer(#[from] serde_json::Error),
    #[error("Invalid skill inventory")]
    Invalid,
    #[error("SSH target is no longer available")]
    Unavailable,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Skill {
    pub digest: Option<String>,
    pub paths: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Inventory {
    pub system: String,
    pub arch: String,
    pub missing: Vec<String>,
    pub skills: BTreeMap<String, Skill>,
}

#[derive(Clone)]
pub(super) struct Change {
    pub target: String,
    pub name: String,
    pub digest: String,
    pub before: Option<String>,
    pub selected: bool,
}

pub(super) type Files = BTreeMap<String, (bool, String)>;

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Request<'a> {
    Scan {
        local: bool,
    },
    Read {
        name: &'a str,
        digest: &'a str,
    },
    Install {
        name: &'a str,
        digest: &'a str,
        before: Option<&'a str>,
        files: &'a Files,
    },
}

fn call<T: DeserializeOwned>(
    target: Option<&str>,
    request: Request<'_>,
    cancelled: &AtomicBool,
) -> Result<T, Error> {
    let host = target.map_or(ScriptHost::Local, |target| {
        ScriptHost::Ssh(target, SshLane::Bulk)
    });
    let script = format!(
        "export PATH=\"$PATH:/opt/homebrew/bin:/usr/local/bin\"\nexec python3 -I -c {}",
        shell_quote(include_str!("worker.py"))
    );
    let mut output = Vec::new();
    run_script(
        host,
        &script,
        serde_json::to_vec(&request)?.as_slice(),
        &mut output,
        ScriptLimits {
            output: if target.is_some() {
                256 * 1024
            } else {
                10 * 1024 * 1024
            },
            idle: Duration::from_secs(20),
        },
        cancelled,
    )?;
    Ok(serde_json::from_slice(&output)?)
}

pub(super) fn scan(target: Option<&str>, cancelled: &AtomicBool) -> Result<Inventory, Error> {
    let mut result: Inventory = call(
        target,
        Request::Scan {
            local: target.is_none(),
        },
        cancelled,
    )?;
    if result.skills.len() > 512
        || result.skills.iter().any(|(key, skill)| {
            key.len() > 96
                || !key
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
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

pub(super) fn prepare(change: &Change, cancelled: &AtomicBool) -> Result<Files, Error> {
    call(
        None,
        Request::Read {
            name: &change.name,
            digest: &change.digest,
        },
        cancelled,
    )
}

pub(super) fn install(change: &Change, files: &Files, cancelled: &AtomicBool) -> Result<(), Error> {
    let installed: bool = call(
        Some(&change.target),
        Request::Install {
            name: &change.name,
            digest: &change.digest,
            before: change.before.as_deref(),
            files,
        },
        cancelled,
    )?;
    installed.then_some(()).ok_or(Error::Invalid)
}
