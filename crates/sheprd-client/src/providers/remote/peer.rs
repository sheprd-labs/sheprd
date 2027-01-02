//! Bind a management grant to the local SSH configuration at approval time.
//! On use recheck that binding, then dial the pinned host directly without
//! applying ssh_config a second time or reusing an unrelated control master.

use std::{ffi::OsString, io::Write, path::Path, process::Command};

use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::Error;
use crate::{
    HostKeys,
    ssh::{self, Destination},
};

#[derive(PartialEq, Eq)]
pub(super) struct Peer {
    destination: Destination,
    keys: Vec<String>,
    pubkey_authentication: &'static str,
    host_key_algorithms: String,
    identities: Vec<String>,
    identities_only: bool,
    revoked_host_keys: Option<String>,
    identity_agent: Option<String>,
    certificates: Vec<String>,
}

impl Peer {
    pub(super) fn inspect(target: &str, stopped: impl Fn() -> bool) -> Result<Self, Error> {
        if stopped() {
            return Err(Error::Cancelled);
        }
        if HostKeys::of(target) != HostKeys::Verify
            || crate::relay_host::is_tunneled_target(target)
            || !plain_target(target)
        {
            return Err(Error::UntrustedHost);
        }
        let (destination, mut keys, config) =
            ssh::checked_destination(target, stopped).map_err(|e| Error::Ssh(Box::new(e)))?;
        let config = Zeroizing::new(config);
        let text = std::str::from_utf8(&config).map_err(|_| Error::UntrustedHost)?;
        if !plain_name(&destination.user)
            || !plain_name(&destination.host)
            || destination.host.contains('@')
            || destination.host.ends_with(".sheprd.invalid")
            || destination.port == 0
            || keys.is_empty()
            || keys.len() > 64
            || keys.iter().any(|key| key.contains(char::is_control))
        {
            return Err(Error::UntrustedHost);
        }
        let mut pubkey_authentication = None;
        let mut host_key_algorithms = None;
        let mut identities = Vec::new();
        let mut identities_only = false;
        let mut revoked_host_keys = None;
        let mut identity_agent = None;
        let mut certificates = Vec::new();
        for line in text.lines() {
            let Some((option, value)) = line.split_once(' ') else {
                continue;
            };
            match option {
                // Never silently route around a configured hop or run a
                // proxy with access to the private control stream.
                "proxycommand" | "proxyjump" | "remotecommand" if value != "none" => {
                    return Err(Error::UntrustedHost);
                }
                // ssh -G expands these paths. Quote them as literals on the
                // second invocation, including any percent signs. Let SSH
                // check the live revocation file (text or KRL) at key exchange.
                "revokedhostkeys" => revoked_host_keys = Some(resolved_path(value)?),
                "identityagent" => {
                    identity_agent = Some(match value {
                        "SSH_AUTH_SOCK" | "$SSH_AUTH_SOCK" => "SSH_AUTH_SOCK".to_owned(),
                        _ => resolved_path(value)?,
                    });
                }
                // ssh -G prints true/false on newer OpenSSH and yes/no on
                // older releases. Never turn a restricted mode into "yes".
                "pubkeyauthentication" => {
                    pubkey_authentication = Some(match value {
                        "yes" | "true" => "yes",
                        "no" | "false" => "no",
                        "host-bound" => "host-bound",
                        "unbound" => "unbound",
                        _ => return Err(Error::UntrustedHost),
                    });
                }
                "hostkeyalgorithms" => {
                    // Only a resolved list, never a modifier of the defaults.
                    if !value.split(',').all(|name| {
                        name.as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_alphanumeric)
                            && name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
                    }) {
                        return Err(Error::UntrustedHost);
                    }
                    host_key_algorithms = Some(value.to_owned());
                }
                "certificatefile" => add_login_path(&mut certificates, value)?,
                "identityfile" => add_login_path(&mut identities, value)?,
                "identitiesonly" => identities_only = value == "yes",
                _ => {}
            }
        }
        keys.sort_unstable();
        keys.dedup();
        Ok(Self {
            destination,
            keys,
            pubkey_authentication: pubkey_authentication.ok_or(Error::UntrustedHost)?,
            host_key_algorithms: host_key_algorithms.ok_or(Error::UntrustedHost)?,
            identities,
            identities_only,
            revoked_host_keys,
            identity_agent,
            certificates,
        })
    }

    pub(super) fn command(
        &self,
        profile: &str,
        nonce: &str,
    ) -> Result<(Command, NamedTempFile), Error> {
        let mut pin = NamedTempFile::new()?;
        let quoted = ssh::route::quote_known_hosts_path(pin.path()).ok_or(Error::UntrustedHost)?;
        let Destination { user, host, port } = &self.destination;
        for key in &self.keys {
            writeln!(pin, "sheprd-provider {key}")?;
        }
        pin.flush()?;

        let mut command = crate::environment::command("ssh");
        local_environment(&mut command);
        command.args(["-F", "none"]).args(ssh::POLICY);
        for option in [
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "ControlPath=none",
            "PermitLocalCommand=no",
            "Tunnel=no",
            "HostKeyAlias=sheprd-provider",
            "GlobalKnownHostsFile=/dev/null",
            "KnownHostsCommand=none",
            "CheckHostIP=no",
            "VerifyHostKeyDNS=no",
            "UpdateHostKeys=no",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
        ] {
            command.args(["-o", option]);
        }
        command
            .arg("-o")
            .arg(format!("UserKnownHostsFile={quoted}"))
            .arg("-o")
            .arg(format!(
                "PubkeyAuthentication={}",
                self.pubkey_authentication
            ))
            .arg("-o")
            .arg(format!("HostKeyAlgorithms={}", self.host_key_algorithms));
        if let Some(path) = &self.revoked_host_keys {
            command.arg("-o").arg(format!("RevokedHostKeys={path}"));
        }
        if let Some(agent) = &self.identity_agent {
            command.arg("-o").arg(format!("IdentityAgent={agent}"));
        }
        for certificate in &self.certificates {
            command
                .arg("-o")
                .arg(format!(r#"CertificateFile="{certificate}""#));
        }
        if self.identities_only {
            command.args(["-o", "IdentitiesOnly=yes"]);
        }
        for identity in &self.identities {
            // -i drops missing files, which can restore default identities
            // even for IdentitiesOnly. Keep the explicit list intact.
            command
                .arg("-o")
                .arg(format!(r#"IdentityFile="{identity}""#));
        }
        command
            .arg("-p")
            .arg(port.to_string())
            .args(["-l", user, "--", host]);
        // Only a fixed profile name and random public correlation ID are in
        // the script. All provider data stays on the private stdin pipe.
        // Match the install locations used by desktop and Simple chat.
        // Only desktop installs a helper alongside its versioned daemon.
        let managed = if profile == "sheprd" {
            let version = option_env!("HERDR_RELEASE_VERSION").unwrap_or("dev");
            format!(
                r#""$HOME/.local/share/herdr-remote-control/bin/"{}"#,
                ssh::quote(version)
            )
        } else {
            String::new()
        };
        let script = format!(
            r#"set -eu
helper=
for dir in {managed} "$HOME/.herdr/bin" "$HOME/.cargo/bin" "$HOME/.local/bin" \
    "$HOME/Applications/Sheprd.app/Contents/MacOS" "$HOME/Applications/Herdr.app/Contents/MacOS" \
    "" "/Applications/Sheprd.app/Contents/MacOS" "/Applications/Herdr.app/Contents/MacOS"; do
    if [ -n "$dir" ]; then helper="$dir/sheprd-acp"; else helper=$(command -v sheprd-acp 2>/dev/null || :); fi
    if [ -x "$helper" ]; then break; fi
done
case "$helper" in /*) ;; *) exit 127 ;; esac
[ -x "$helper" ] || exit 127
export SHEPRD_PROVIDER_REMOTE=1 SHEPRD_PROVIDER_REMOTE_PROFILE={profile} SHEPRD_PROVIDER_REMOTE_NONCE={nonce}
exec "$helper" providers --json"#
        );
        command.arg(format!("/bin/sh -c {}", ssh::quote(&script)));
        Ok((command, pin))
    }
}

// Unlike IdentityAgent, these paths can still contain templates in ssh -G.
// The private dial has a different original hostname and host-key alias.
fn add_login_path(paths: &mut Vec<String>, value: &str) -> Result<(), Error> {
    if paths.len() >= 64
        || value.contains(['%', '$', '"'])
        || value.contains(char::is_control)
        || (!cfg!(windows) && value.contains('\\'))
        || !(value == "none" || value.starts_with("~/") || Path::new(value).is_absolute())
    {
        return Err(Error::UntrustedHost);
    }
    paths.push(if cfg!(windows) {
        value.replace('\\', "/")
    } else {
        value.to_owned()
    });
    Ok(())
}

fn resolved_path(value: &str) -> Result<String, Error> {
    if value == "none" {
        return Ok(value.to_owned());
    }
    if value.contains(char::is_control) {
        return Err(Error::UntrustedHost);
    }
    ssh::route::quote_known_hosts_path(Path::new(value)).ok_or(Error::UntrustedHost)
}

fn plain_target(target: &str) -> bool {
    let name = target.strip_prefix("ssh://").unwrap_or(target);
    plain_name(name)
        && name.matches('@').count() <= 1
        && !name.starts_with('@')
        && !name.ends_with('@')
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.len() <= 1024
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-+:@[]%".contains(&c))
}

// Start SSH with only what it needs locally. -F none also suppresses
// SendEnv, SetEnv, hook commands, and configured agent/socket forwards.
fn local_environment(command: &mut Command) {
    let take = |name: &str| -> Option<OsString> {
        command
            .get_envs()
            .find(|(key, _)| *key == name)
            .map_or_else(
                || std::env::var_os(name),
                |(_, value)| value.map(ToOwned::to_owned),
            )
    };
    let keep: Vec<_> = ["HOME", "PATH", "SSH_AUTH_SOCK", "USERPROFILE", "SystemRoot"]
        .into_iter()
        .filter_map(|key| Some((key, take(key)?)))
        .collect();
    command.env_clear().envs(keep);
}
