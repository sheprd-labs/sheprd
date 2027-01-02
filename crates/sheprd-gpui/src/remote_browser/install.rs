//! Puts the `herdr-gpui` shim, and Sheprd's agent skills, on each saved SSH
//! host a window connects to, through its Herdr or its herdr-core, once per
//! run, unless the user removed the skills or the settings keep them off
//! hosts; once they remove it, takes both off again. Like the
//! local skill, a file is written or removed only where it is missing or
//! carries this app's marker: a file of the same name the user wrote is left
//! alone, and nothing else on the host changes. A host offline when the
//! choice changed is updated when a window next connects to it.
use crate::{
    SheprdWindow,
    agent_skill::{AgentSkill, Choice, NAMES, host as skills},
};
use gpui::{Context, Global};
use sheprd_client::{ConnectTarget, ScriptHost, ScriptLimits, run_script};
use std::{
    collections::HashMap,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

pub(super) const SHIM: &str = concat!(
    // Python reads its program from standard input, so the caller's own,
    // which may hold a brief, moves to descriptor 3; a closed one reads empty.
    "#!/bin/sh\ncore_work() {\n(: 3<&0) 2>/dev/null || exec </dev/null\nexec python3 - \"$@\" 3<&0 <<'SHEPRD_WORK_PY'\n",
    include_str!("../remote_work/shim.py"),
    "\nSHEPRD_WORK_PY\n}\n",
    "find_remote_control() {\n",
    crate::remote::program::find_program!(),
    "}\n",
    include_str!("herdr-gpui.sh"),
);
/// Where agents on the host run the shim from; their shell expands `~`.
pub(super) const SHIM_COMMAND: &str = "~/.local/state/herdr/gpui/bin/herdr-gpui";

/// Writes standard input to the shim's path unless the user has a file of
/// their own there.
// i18n: data
pub(super) const SHIM_SCRIPT: &str = r#"set -eu
dir="$HOME/.local/state/herdr/gpui/bin"
file="$dir/herdr-gpui"
if [ -e "$file" ] && ! grep -q herdr-gpui-managed-shim "$file"; then exit 0; fi
mkdir -p "$dir"
tmp="$file.new.$$"
trap 'rm -f "$tmp"' EXIT
cat >"$tmp"
chmod 755 "$tmp"
mv -f "$tmp" "$file""#;

/// Removes the shim this app wrote, keeping a file the user wrote there.
// i18n: data
pub(super) const REMOVE_SHIM_SCRIPT: &str = r#"set -u
shim="$HOME/.local/state/herdr/gpui/bin/herdr-gpui"
if [ -f "$shim" ] && grep -q herdr-gpui-managed-shim "$shim"; then rm -f "$shim"; fi
"#;

const LIMITS: ScriptLimits = ScriptLimits {
    output: 4096,
    idle: Duration::from_secs(30),
};

/// A saved device, the machine it names, and the choice applied there.
type Key = (crate::browser::Scope, ConnectTarget, Choice);

/// Tries of one choice on one host in a run, the first included.
const TRIES: u8 = 3;
/// How long a failed try waits before the next.
const RETRY: Duration = Duration::from_secs(60);

/// The hosts tried this run. One that worked is done, and one that failed is
/// tried a few times more, so a dropped connection does not leave it without
/// the skills, while a host without a POSIX shell is not asked on every
/// tick. A changed choice, or a device edited to name another machine, is
/// applied again.
#[derive(Default)]
struct Tried(HashMap<Key, Try>);

#[derive(Default)]
struct Try {
    count: u8,
    /// When a failed try may run again; `None` while one runs or once done.
    again: Option<Instant>,
}

impl Global for Tried {}

impl Tried {
    /// Whether to apply `key` now, recording the try.
    fn begin(&mut self, key: &Key, now: Instant) -> bool {
        let tried = self.0.entry(key.clone()).or_default();
        if tried.count > 0 && tried.again.is_none_or(|again| now < again) {
            return false;
        }
        tried.count += 1;
        tried.again = None;
        true
    }

    fn failed(&mut self, key: &Key, now: Instant) {
        if let Some(tried) = self.0.get_mut(key)
            && tried.count < TRIES
        {
            tried.again = Some(now + RETRY);
        }
    }
}

enum InstallHost {
    Remote(sheprd_remote::teleport::Host),
    Wsl(String),
}

impl InstallHost {
    /// Blocking: a short session on the host. Run off the UI thread.
    fn run(
        &self,
        script: &str,
        input: &[u8],
        cancelled: &AtomicBool,
    ) -> Result<String, sheprd_client::Error> {
        let mut output = Vec::new();
        match self {
            Self::Remote(host) => host.stream(script, input, &mut output, LIMITS, cancelled),
            Self::Wsl(distro) => run_script(
                ScriptHost::Wsl(distro),
                script,
                input,
                &mut output,
                LIMITS,
                cancelled,
            ),
        }?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    /// Whether the host got a skill it lacked, rather than only updates.
    fn install(
        &self,
        names: &[&str],
        cancelled: &AtomicBool,
    ) -> Result<bool, sheprd_client::Error> {
        self.run(SHIM_SCRIPT, SHIM.as_bytes(), cancelled)?;
        let report = self.run(&skills::programs_script(), &[], cancelled)?;
        let bundle = skills::bundle(names, SHIM_COMMAND, &skills::programs(&report));
        let report = self.run(&skills::install_script(names), bundle.as_bytes(), cancelled)?;
        Ok(report.lines().any(|line| line == skills::ADDED))
    }

    /// Whether this added a skill the host lacked.
    fn apply(&self, choice: Choice) -> crate::Result<bool> {
        let never = AtomicBool::new(false);
        match choice {
            Choice::Installed => self.install(&NAMES, &never),
            Choice::Declined => self
                .run(
                    &format!("{REMOVE_SHIM_SCRIPT}{}", skills::remove_script()),
                    &[],
                    &never,
                )
                .map(|_| false),
        }
        .map_err(crate::Error::RemoteAgentTools)
    }
}

/// Puts the shim and the skills `names` on `host` at once, as the person
/// asked. Blocking; run off the UI thread.
pub(crate) fn install_skills(
    host: &sheprd_remote::teleport::Host,
    names: &[&str],
    cancelled: &AtomicBool,
) -> Result<(), sheprd_client::Error> {
    InstallHost::Remote(host.clone())
        .install(names, cancelled)
        .map(drop)
}

impl SheprdWindow {
    /// Applies the user's skill choice to each connected saved SSH host not
    /// tried with it yet, unless the settings keep the app off SSH hosts. Other
    /// clients cannot run host scripts.
    pub(super) fn install_remote_agent_tools(&mut self, cx: &mut Context<Self>) {
        if !cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            return;
        }
        let Some(choice) = AgentSkill::remote_choice(cx) else {
            return;
        };
        for (index, endpoint) in self.endpoints.iter().enumerate() {
            let live = if index == self.selected_endpoint {
                &self.live
            } else {
                &endpoint.live
            };
            let host = match endpoint.saved_target() {
                ConnectTarget::Wsl { distro, .. } => InstallHost::Wsl(distro.clone()),
                target if target.is_remote() => {
                    let Ok(host) = sheprd_remote::teleport::Host::new(target) else {
                        continue;
                    };
                    InstallHost::Remote(host)
                }
                _ => continue,
            };
            // Connected to its Herdr, or to its herdr-core alone.
            let connected = live.snapshot.is_some()
                || self
                    .core_terminals
                    .is_connected(&crate::core_terminals::Host::of(&crate::browser::scope(
                        endpoint,
                    )));
            if !endpoint.enabled || !connected {
                continue;
            }
            let key = (
                crate::browser::scope(endpoint),
                endpoint.saved_target().clone(),
                choice,
            );
            let now = cx.background_executor().now();
            if !cx.default_global::<Tried>().begin(&key, now) {
                continue;
            }
            let label = endpoint.label.clone();
            let work = cx
                .background_executor()
                .spawn(async move { host.apply(choice) });
            cx.spawn(async move |_, cx| match work.await {
                Ok(added) => {
                    tracing::info!(?choice, added, "Updated the agent tools on an SSH host");
                    if added {
                        cx.update(|cx| crate::agent_skill::notice::added(label, cx));
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, ?choice, "Cannot update the agent tools on an SSH host");
                    cx.update(|cx| {
                        let now = cx.background_executor().now();
                        cx.default_global::<Tried>().failed(&key, now);
                    });
                }
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests;
