//! Both OpenSSH tools are deterministic stand-ins. The command launched by
//! the real client executes its remote shell adapter against a private HOME.
//! The isolated test process avoids mutating the parent test runner's PATH.

use std::{fs, path::Path};

use super::*;
use crate::providers::{EVENT_LIMIT, REQUEST_LIMIT};
use crate::test_executable::write;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const SSH: &str = r#"#!/bin/sh
set -eu
if [ "$1" = -G ]; then
    printf 'user alice\nhostname %s\nport 2222\nuserknownhostsfile %s/known\nhostkeyalias pinned\n' "$(/bin/cat "$HOME/host")" "$HOME"
    /bin/cat "$HOME/options"
    exit 0
fi
[ -z "${FIXTURE_PROVIDER_KEY-}" ] || exit 3
for required in '-F none' 'BatchMode=yes' 'ControlPath=none' 'StrictHostKeyChecking=yes' 'ForwardAgent=no' 'ClearAllForwardings=yes' 'KnownHostsCommand=none' 'UpdateHostKeys=no' '-p 2222 -l alice -- fixture.invalid'; do
    case "$*" in *"$required"*) ;; *) exit 4 ;; esac
done
case "$*" in *test-private-key*|*private-callback*) exit 5 ;; esac
for option in 'PubkeyAuthentication=no' 'HostKeyAlgorithms=ssh-ed25519' 'IdentitiesOnly=yes' 'IdentityFile="~/missing key"' \
    'RevokedHostKeys="/tmp/revoked %% keys"' 'IdentityAgent="/tmp/agent socket"' 'CertificateFile="~/.ssh/work cert"' 'CertificateFile="/tmp/second cert"'; do
    found=no
    for arg; do
        if [ "$arg" = "$option" ]; then found=yes; fi
    done
    [ "$found" = yes ] || exit 12
done
for arg; do
    case "$arg" in
        UserKnownHostsFile=*)
            file=${arg#UserKnownHostsFile=\"}
            file=${file%\"}
            case "$(/bin/cat "$file")" in "sheprd-provider ssh-ed25519 synthetic") : > "$HOME/pinned" ;; *) exit 6 ;; esac
            ;;
    esac
    last=$arg
done
[ -e "$HOME/pinned" ] || exit 7
: > "$HOME/contact"
exec /bin/sh -c "$last"
"#;

const HELPER: &str = r#"#!/bin/sh
set -eu
[ "$#" -eq 2 ] && [ "$1" = providers ] && [ "$2" = --json ]
[ "$SHEPRD_PROVIDER_REMOTE" = 1 ] && [ "$SHEPRD_PROVIDER_REMOTE_PROFILE" = simple ]
mode=$(/bin/cat "$HOME/mode")
nonce=$SHEPRD_PROVIDER_REMOTE_NONCE
if [ "$mode" = wrong-nonce ]; then nonce=stale; fi
printf '{"version":1,"capability":"manage-providers","profile":"simple","nonce":"%s"}\n' "$nonce"
IFS= read -r message
: > "$HOME/sent"
case "$message" in *'"profile":"simple"'*) ;; *) exit 9 ;; esac
case "$mode" in
    oversized) /bin/cat "$HOME/oversized"; exit 0 ;;
    disconnect) exit 0 ;;
    revoke)
        echo '{"version":1,"event":"progress","message":"ready"}'
        IFS= read -r extra
        exit 10 ;;
    login)
        echo '{"version":1,"event":"login","url":"https://auth.openai.com/oauth/authorize?state=sample","code":"","expires_in":180}'
        IFS= read -r callback
        [ "$callback" = '{"op":"callback","input":"private-callback"}' ] ;;
    key) case "$message" in *'"key":"test-private-key"'*) ;; *) exit 11 ;; esac ;;
esac
echo '{"version":1,"event":"result","snapshot":{"profile":"simple","revision":3,"catalog":[],"providers":[],"default_choice":null,"imports":[{"source":"codex-cli","kind":"openai-codex","audience":"fixture","label":"local only"}]}}'
"#;

#[test]
fn ssh_control_pipe() -> Result {
    sandbox("ssh_control_pipe", None, exercise)
}

fn sandbox(name: &str, helper: Option<&Path>, run: fn(&Path) -> Result) -> Result {
    if std::env::var_os("SHEPRD_ISOLATED_PROVIDER_FIXTURE").is_some() {
        let root = std::env::current_dir()?;
        assert_eq!(std::env::var_os("PATH").as_deref(), Some(root.as_os_str()));
        assert_eq!(std::env::var_os("HOME").as_deref(), Some(root.as_os_str()));
        assert_eq!(fs::read_to_string(root.join("ssh"))?, SSH);
        return run(&root);
    }
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    write(root.join("ssh"), SSH, 0o700)?;
    write(
        root.join("ssh-keygen"),
        r#"#!/bin/sh
set -eu
while read -r name key; do
    if [ "$name" = "$2" ]; then echo "$name $key"; fi
done < "$4"
"#,
        0o700,
    )?;
    fs::write(
        root.join("known"),
        "pinned ssh-ed25519 synthetic\n[pinned]:2222 ssh-ed25519 unrelated\n",
    )?;
    fs::write(root.join("host"), "fixture.invalid")?;
    fs::write(
        root.join("options"),
        "pubkeyauthentication false\nhostkeyalgorithms ssh-ed25519\n\
         identitiesonly yes\nidentityfile ~/missing key\n\
         revokedhostkeys /tmp/revoked % keys\nidentityagent /tmp/agent socket\n\
         certificatefile ~/.ssh/work cert\ncertificatefile /tmp/second cert\n",
    )?;
    let install = root.join(".herdr/bin");
    fs::create_dir_all(&install)?;
    if let Some(path) = helper {
        std::os::unix::fs::symlink(path, install.join("sheprd-acp"))?;
    } else {
        write(install.join("sheprd-acp"), HELPER, 0o700)?;
    }
    let mut command = Command::new(std::env::current_exe()?);
    command
        .env_clear()
        .current_dir(&root)
        .env("HOME", &root)
        .env("PATH", &root)
        .env("TMPDIR", &root)
        .env("SHEPRD_ISOLATED_PROVIDER_FIXTURE", "1")
        .env("FIXTURE_PROVIDER_KEY", "test-private-key")
        .args([
            "--exact",
            &format!(
                "{}::{name}",
                module_path!().split_once("::").ok_or("missing module")?.1
            ),
        ]);
    if let Some(path) = helper {
        command.env("SHEPRD_TEST_REMOTE_ACP", path).arg("--ignored");
    }
    let output = command.output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        root.join("contact").is_file(),
        "the isolated test did not run"
    );
    Ok(())
}

fn exercise(root: &Path) -> Result {
    let options = fs::read_to_string(root.join("options"))?;
    let global = root.join("global keys");
    fs::write(&global, "@revoked pinned ssh-ed25519 synthetic\n")?;
    fs::write(
        root.join("options"),
        format!("{options}globalknownhostsfile {}\n", global.display()),
    )?;
    assert!(matches!(
        ManageProviders::authorize_ssh("alias", "simple"),
        Err(Error::Ssh(_))
    ));
    for invalid in [
        options.replace("~/missing key", "~/.ssh/%n"),
        options.replace("false", "unknown"),
        options.replace("ssh-ed25519", "+ssh-ed25519"),
    ] {
        fs::write(root.join("options"), invalid)?;
        assert!(matches!(
            ManageProviders::authorize_ssh("alias", "simple"),
            Err(Error::UntrustedHost)
        ));
    }
    fs::write(root.join("options"), &options)?;
    let grant = ManageProviders::authorize_ssh("alias", "simple")?;
    assert_eq!(grant.profile(), "simple");
    assert_eq!(grant.target(), "alias");
    let cancel = AtomicBool::new(false);
    let snapshot = Request::new("simple", Operation::Snapshot);
    let save = Request::new(
        "simple",
        Operation::Save {
            revision: 0,
            draft: Draft {
                key: Some("test-private-key".into()),
                ..Draft::default()
            },
        },
    );
    let run = |r: &Request| grant.run(r, &cancel, |_| panic!("unexpected event"));
    assert!(matches!(
        run(&Request::new("sheprd", Operation::Snapshot)),
        Err(Error::RemoteDenied)
    ));
    assert!(matches!(
        run(&Request::new(
            "simple",
            Operation::Import {
                revision: 0,
                source: "codex-cli".into(),
                kind: "openai-codex".into(),
                audience: "https://fixture.invalid".into(),
                alias: "Fixture".into(),
                consent: true
            }
        )),
        Err(Error::RemoteDenied)
    ));
    assert!(!root.join("contact").exists());

    let oversized = Request::new(&"x".repeat(REQUEST_LIMIT), Operation::Snapshot);
    assert!(matches!(run(&oversized), Err(Error::Limit)));
    assert!(!grant.revoked());
    assert!(!root.join("contact").exists());

    fs::File::create(root.join("oversized"))?.set_len((EVENT_LIMIT + 1) as u64)?;
    fs::write(root.join("mode"), "oversized")?;
    let clone = grant.clone();
    assert!(matches!(run(&snapshot), Err(Error::Limit)));
    assert!(matches!(
        clone.run(&snapshot, &cancel, |_| {}),
        Err(Error::Cancelled)
    ));
    fs::remove_file(root.join("sent"))?;

    let grant = ManageProviders::authorize_ssh("alias", "simple")?;
    let run = |r: &Request| grant.run(r, &cancel, |_| panic!("unexpected event"));
    fs::write(root.join("mode"), "wrong-nonce")?;
    assert!(matches!(run(&save), Err(Error::RemoteHandshake)));
    assert!(!root.join("sent").exists());

    assert!(matches!(run(&save), Err(Error::Cancelled)));
    let grant = ManageProviders::authorize_ssh("alias", "simple")?;
    let run = |r: &Request| grant.run(r, &cancel, |_| panic!("unexpected event"));
    fs::write(root.join("mode"), "key")?;
    let result = run(&save)?;
    assert_eq!(result.revision, 3);
    assert!(result.imports.is_empty());

    fs::write(root.join("mode"), "login")?;
    let (send, recv) = mpsc::channel();
    let request = Request::new("simple", manual());
    let result = grant.run_with_callback(
        &request,
        &cancel,
        |event| {
            assert!(matches!(event, Event::Login { .. }));
            assert!(send.send("private-callback".into()).is_ok());
        },
        &recv,
    )?;
    assert_eq!(result.profile, "simple");

    fs::write(root.join("mode"), "disconnect")?;
    assert!(matches!(run(&snapshot), Err(Error::Incompatible)));
    assert!(matches!(run(&snapshot), Err(Error::Cancelled)));
    let grant = ManageProviders::authorize_ssh("alias", "simple")?;
    fs::write(root.join("mode"), "revoke")?;
    let clone = grant.clone();
    assert!(matches!(
        clone.run(&snapshot, &cancel, |_| grant.revoke()),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        clone.run(&snapshot, &cancel, |_| {}),
        Err(Error::Cancelled)
    ));

    for (before, after) in [
        ("false", "true"),
        ("ssh-ed25519", "rsa-sha2-512"),
        ("missing key", "other key"),
        ("revoked % keys", "different keys"),
        ("agent socket", "different socket"),
        ("second cert", "different cert"),
    ] {
        let lease = ManageProviders::authorize_ssh("alias", "simple")?;
        fs::write(root.join("options"), options.replace(before, after))?;
        assert!(matches!(
            lease.run(&save, &cancel, |_| {}),
            Err(Error::UntrustedHost)
        ));
        assert!(lease.revoked());
        fs::write(root.join("options"), &options)?;
    }

    for (file, replacement) in [
        ("host", "other.invalid"),
        ("host", "fixture.invalid\nproxyjump unwanted"),
        ("known", ""),
        ("known", "pinned ssh-ed25519 changed\n"),
    ] {
        let lease = ManageProviders::authorize_ssh("alias", "simple")?;
        let path = root.join(file);
        let old = fs::read(&path)?;
        fs::write(&path, replacement)?;
        assert!(matches!(
            lease.run(&snapshot, &cancel, |_| {}),
            Err(Error::UntrustedHost)
        ));
        fs::write(&path, old)?;
        assert!(lease.revoked());
    }
    crate::set_host_keys("alias", crate::HostKeys::Skip);
    assert!(matches!(
        ManageProviders::authorize_ssh("alias", "simple"),
        Err(Error::UntrustedHost)
    ));
    Ok(())
}

#[test]
#[ignore = "set SHEPRD_TEST_REMOTE_ACP to a sheprd-acp built with --features lumen"]
fn installed_helper_over_isolated_ssh() -> Result {
    let path = std::env::var_os("SHEPRD_TEST_REMOTE_ACP").ok_or("missing helper path")?;
    let path = Path::new(&path);
    assert!(path.is_absolute() && path.is_file());
    sandbox("installed_helper_over_isolated_ssh", Some(path), |root| {
        let version = option_env!("HERDR_RELEASE_VERSION").unwrap_or("dev");
        assert!(!version.contains(['/', '\\']) && !matches!(version, ".." | "."));
        let managed = root
            .join(".local/share/herdr-remote-control/bin")
            .join(version);
        fs::create_dir_all(&managed)?;
        for profile in ["simple", "sheprd"] {
            if profile == "sheprd" {
                // Exercise desktop's managed install without PATH fallback.
                fs::rename(
                    root.join(".herdr/bin/sheprd-acp"),
                    managed.join("sheprd-acp"),
                )?;
            }
            let grant = ManageProviders::authorize_ssh("alias", profile)?;
            let snapshot = grant.run(
                &Request::new(profile, Operation::Snapshot),
                &AtomicBool::new(false),
                |_| panic!("unexpected event"),
            )?;
            assert_eq!(snapshot.profile, profile);
            assert_eq!(snapshot.revision, 0);
            assert!(snapshot.providers.is_empty() && snapshot.imports.is_empty());
        }
        Ok(())
    })
}
