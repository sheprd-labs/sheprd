//! Real OpenSSH, provider management and headless Lumen chat. Build the
//! Lumen helper, then run with SHEPRD_TEST_REMOTE_ACP set to its absolute
//! path and cargo test -p sheprd-client --test remote_moltis -- --ignored.
//! No system SSH configuration, user home, credential store or external
//! network is mounted in the fixture.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use sheprd_chat_protocol::{self as chat, Agent, ClientMessage, EntryKind, ServerMessage, Status};
use sheprd_client::{
    new_command,
    providers::{Draft, Error, ManageProviders, Operation, Request, Snapshot},
    script_command,
};

const HOST: &str = "approved";
const WAIT: Duration = Duration::from_secs(15);
const MODEL: &str = "z-selected";

#[test]
#[ignore = "requires Linux user namespaces, Bubblewrap, OpenSSH server and a Lumen helper"]
fn approved_ssh_stream() {
    let suite = env::current_exe().unwrap();
    if suite == Path::new("/suite") {
        assert_eq!(env::var("HOME").unwrap(), "/client");
        assert!(Path::new("/client/isolated").is_file());
        return exercise();
    }
    let binary = env::var_os("SHEPRD_TEST_REMOTE_ACP").expect("provide a Lumen helper path");
    let binary = Path::new(&binary);
    assert!(binary.is_absolute() && binary.is_file());
    let private = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    // Parallel builds can replace the source binary during the test.
    let copy = private.path().join("sheprd-acp");
    fs::copy(binary, &copy).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/remote_moltis/fixture.sh");
    let status = new_command("/usr/bin/timeout")
        .env_clear()
        .args([
            "90",
            "/usr/bin/bwrap",
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--uid",
            "1000",
            "--gid",
            "1000",
            "--die-with-parent",
            "--new-session",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--dir",
            "/tmp",
            "--dir",
            "/etc",
            "--dir",
            "/run",
            "--ro-bind",
        ])
        .arg(copy)
        .args(["/home/fixture/.herdr/bin/sheprd-acp", "--ro-bind"])
        .arg(suite)
        .args(["/suite", "--ro-bind"])
        .arg(fixture)
        .args([
            "/client/isolated",
            "--chdir",
            "/client",
            "--setenv",
            "HOME",
            "/client",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--",
            "/bin/sh",
            "/client/isolated",
        ])
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "isolated OpenSSH fixture failed: {status}"
    );
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn listen() -> Process {
    let mut daemon = Process(
        new_command("/usr/sbin/sshd")
            .env_clear()
            .args(["-e", "-D"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut log = BufReader::new(daemon.0.stderr.take().unwrap());
    let mut line = String::new();
    log.read_line(&mut line).unwrap();
    assert!(
        line.starts_with("Server listening on 127.0.0.1 port 2222"),
        "{line}"
    );
    thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));
    daemon
}

fn manage(grant: &ManageProviders, op: Operation) -> Result<Snapshot, Error> {
    grant.run(
        &Request::new(grant.profile(), op),
        &AtomicBool::new(false),
        |_| {},
    )
}

fn request(listener: &TcpListener, route: &str) -> (TcpStream, Value) {
    let (socket, peer) = listener.accept().unwrap();
    assert!(peer.ip().is_loopback());
    socket.set_read_timeout(Some(WAIT)).unwrap();
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with(route), "{line}");
    let mut length = 0usize;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        assert!(!lower.starts_with("authorization:") && !lower.contains("fixture-local-only"));
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    assert!(length < 1024 * 1024);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("fixture-local-only"));
    let value = if length == 0 {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (reader.into_inner(), value)
}

struct Configured {
    grant: ManageProviders,
    choice: String,
    listener: TcpListener,
}

fn configure(profile: &str) -> Configured {
    let grant = ManageProviders::authorize_ssh(HOST, profile).unwrap();
    let initial = manage(&grant, Operation::Snapshot).unwrap();
    assert_eq!(initial.profile, profile);
    assert!(initial.imports.is_empty() && initial.providers.is_empty());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let discover = listener.try_clone().unwrap();
    let mock = thread::spawn(move || {
        let (mut stream, _) = request(&discover, "GET /v1/models ");
        let list = json!({"data":[{"id":"a-default"},{"id":MODEL}]}).to_string();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}", list.len()).unwrap();
    });
    let saved = manage(
        &grant,
        Operation::Save {
            revision: initial.revision,
            draft: Draft {
                alias: "Loopback".into(),
                kind: "custom".into(),
                endpoint: endpoint.clone(),
                ..Draft::default()
            },
        },
    )
    .unwrap();
    mock.join().unwrap();
    let account = saved
        .providers
        .iter()
        .find(|p| p.endpoint == endpoint)
        .unwrap();
    assert!(account.enabled && account.ready && !account.has_key);
    let choice = account
        .models
        .iter()
        .find(|m| m.id == MODEL)
        .unwrap()
        .choice
        .clone();
    assert_ne!(saved.default_choice.as_ref(), Some(&choice));
    let updated = manage(
        &grant,
        Operation::Select {
            revision: saved.revision,
            choice: choice.clone(),
        },
    )
    .unwrap();
    assert_eq!(updated.default_choice.as_ref(), Some(&choice));
    Configured {
        grant,
        choice,
        listener,
    }
}

fn exercise() {
    assert!(env::var_os("SSH_AUTH_SOCK").is_some());
    assert_eq!(env::var("OPENAI_API_KEY").unwrap(), "fixture-local-only");
    let daemon = listen();
    // Verify that the server guard actually catches a client using the
    // fixture's forwarding directives. No provider request in this probe.
    let control = new_command("/usr/bin/ssh")
        .args(["-T", HOST, "true"])
        .status()
        .unwrap();
    assert_eq!(control.code(), Some(90));
    let simple = configure("simple");
    let desktop = configure("sheprd");
    assert_ne!(simple.choice, desktop.choice);
    assert!(matches!(
        simple.grant.run(
            &Request::new("sheprd", Operation::Snapshot),
            &AtomicBool::new(false),
            |_| {}
        ),
        Err(Error::RemoteDenied)
    ));

    // Normal chat SSH uses the user's ordinary route. Remove the hostile
    // forwarding directives injected for the private management checks.
    fs::copy("/client/chat_config", "/etc/ssh/ssh_config").unwrap();
    for (selected, other) in [(&simple, &desktop), (&desktop, &simple)] {
        let profile = selected.grant.profile();
        let inventory = script_command(HOST, &format!(
            "export SHEPRD_PROVIDER_PROFILE={profile}; exec ~/.herdr/bin/sheprd-acp agents --json"
        )).unwrap().output().unwrap();
        assert!(inventory.status.success());
        let agent = chat::HostAgents::parse(&inventory.stdout)
            .unwrap()
            .agents
            .into_iter()
            .find(|a| a.agent == Agent::Moltis)
            .unwrap();
        assert!(
            agent
                .model_choices()
                .iter()
                .any(|m| m.id == selected.choice)
        );
        assert!(!agent.model_choices().iter().any(|m| m.id == other.choice));
        stream(selected);
    }

    // Neither profile may receive a retry, a fallback or a duplicate.
    for listener in [&simple.listener, &desktop.listener] {
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    // Revoke while the remote helper is still waiting on discovery.
    let prior = simple.grant.clone();
    let in_flight = simple.grant.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let revision = manage(&in_flight, Operation::Snapshot).unwrap().revision;
    let pending = thread::spawn(move || {
        manage(
            &in_flight,
            Operation::Save {
                revision,
                draft: Draft {
                    alias: "Pending".into(),
                    kind: "custom".into(),
                    endpoint,
                    ..Draft::default()
                },
            },
        )
    });
    let (mut held, _) = request(&listener, "GET /v1/models ");
    simple.grant.revoke();
    assert!(matches!(pending.join().unwrap(), Err(Error::Cancelled)));
    // SSH teardown must also cancel remote work, before any response.
    let mut byte = [0; 1];
    assert_eq!(held.read(&mut byte).unwrap(), 0);
    let fresh = ManageProviders::authorize_ssh(HOST, "simple").unwrap();
    assert_eq!(
        manage(&fresh, Operation::Snapshot).unwrap().revision,
        revision
    );
    assert!(matches!(
        manage(&prior, Operation::Snapshot),
        Err(Error::Cancelled)
    ));
    drop(daemon);
    let prior = desktop.grant.clone();
    assert!(matches!(
        manage(&desktop.grant, Operation::Snapshot),
        Err(Error::RemoteHandshake)
    ));
    assert!(matches!(
        manage(&prior, Operation::Snapshot),
        Err(Error::Cancelled)
    ));
    assert!(!Path::new("/client/.local/state").exists());
}

fn stream(selected: &Configured) {
    let profile = selected.grant.profile();
    let id = chat::EndpointId::random();
    let dir =
        chat::endpoint_dir_with(|key| (key == "HOME").then(|| "/home/fixture".into())).unwrap();
    let path = chat::endpoint_path(&dir, &id);
    let script = format!(
        r#"set -eu
export SHEPRD_PROVIDER_PROFILE={profile}
helper=$HOME/.herdr/bin/sheprd-acp
{endpoint}={id} "$helper" --headless --no-gateway moltis </dev/null >/dev/null &
worker=$!
trap 'kill "$worker" 2>/dev/null || :' EXIT
until test -S '{path}'; do kill -0 "$worker"; sleep 0.02; done
"$helper" connect {id}"#,
        endpoint = chat::ENDPOINT_ENV,
        path = path.display()
    );
    let mut ssh = Process(
        script_command(HOST, &script)
            .unwrap()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut writer = ssh.0.stdin.take().unwrap();
    let mut reader = ssh.0.stdout.take().unwrap();
    chat::write_frame(
        &mut writer,
        &ClientMessage::Hello {
            client: chat::ClientKind::Gui,
            revision: chat::REVISION,
            since: None,
            version: chat::VERSION,
            drafts: false,
            auth: false,
            initial_tail: 0,
            lazy_media: false,
            viewed: false,
            reports: false,
            roles: false,
            time_limits: false,
            private_notes: false,
        },
    )
    .unwrap();
    let mut transcript = chat::Transcript::new("Lumen");
    until(&mut reader, &mut transcript, |t| {
        t.status == Status::Idle && t.session.is_some()
    });
    assert!(transcript.options.iter().any(|o| o.id == "model"
        && matches!(&o.kind, chat::OptionKind::Select { current, .. } if current == &selected.choice)));

    let listener = selected.listener.try_clone().unwrap();
    let (release, gate) = mpsc::sync_channel(1);
    let expected = format!("answer from {profile}");
    let mock = thread::spawn(move || {
        let (mut stream, body) = request(&listener, "POST /v1/chat/completions ");
        assert_eq!(body["stream"], true);
        assert_eq!(body["model"], MODEL);
        assert!(
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "user" && m["content"].to_string().contains(&expected))
        );
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        for part in ["remote ", "stream"] {
            let data = json!({"choices":[{"index":0,"delta":{"content": part}}]});
            write!(stream, "data: {data}\n\n").unwrap();
            gate.recv_timeout(WAIT).unwrap();
        }
        let end = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
        write!(stream, "data: {end}\n\ndata: [DONE]\n\n").unwrap();
    });
    chat::write_frame(
        &mut writer,
        &ClientMessage::Command {
            id: chat::CommandId::random(),
            command: chat::Command::Prompt {
                text: format!("answer from {profile}"),
                attachments: vec![],
                origin: None,
            },
        },
    )
    .unwrap();
    for expected in ["remote ", "remote stream"] {
        until(&mut reader, &mut transcript, |t| {
            t.entries
                .iter()
                .any(|entry| matches!(&entry.kind, EntryKind::Agent { text } if text == expected))
        });
        assert_eq!(transcript.status, Status::Working);
        release.send(()).unwrap();
    }
    until(&mut reader, &mut transcript, |t| t.status == Status::Idle);
    mock.join().unwrap();

    // A failed request must not silently route to the account on the
    // other profile, or the first model on this endpoint.
    chat::write_frame(
        &mut writer,
        &ClientMessage::Command {
            id: chat::CommandId::random(),
            command: chat::Command::Prompt {
                text: "do not reroute".into(),
                attachments: vec![],
                origin: None,
            },
        },
    )
    .unwrap();
    until(&mut reader, &mut transcript, |t| {
        t.status == Status::Working
    });
    let (mut transport, body) = request(&selected.listener, "POST /v1/chat/completions ");
    assert_eq!(body["model"], MODEL);
    write!(
        transport,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    drop(transport);
    until(&mut reader, &mut transcript, |t| t.status == Status::Idle);
    assert!(
        transcript
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.kind {
                EntryKind::Turn(turn) => Some(turn.end),
                _ => None,
            })
            .is_some_and(|end| end == chat::TurnEnd::Failed)
    );
}

fn until(
    reader: &mut impl Read,
    transcript: &mut chat::Transcript,
    done: impl Fn(&chat::Transcript) -> bool,
) {
    while !done(transcript) {
        match chat::read_frame::<_, ServerMessage>(reader)
            .unwrap()
            .expect("SSH closed")
        {
            ServerMessage::Snapshot {
                transcript: value, ..
            } => *transcript = *value,
            ServerMessage::Change { change, .. } => transcript.apply(&change).unwrap(),
            ServerMessage::Ack {
                rejected: Some(e), ..
            } => panic!("rejected: {e:?}"),
            _ => {}
        }
        assert!(
            !matches!(
                transcript.status,
                Status::Failed { .. } | Status::Exited { .. }
            ),
            "{:?}",
            transcript.status
        );
    }
}
