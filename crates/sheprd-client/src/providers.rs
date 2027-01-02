//! Blocking local and authorized SSH provider setup. Run on a background task. Pass only a
//! trusted helper path. Requests and login events belong to this pipe alone.
mod error;
mod remote;

pub use error::Error;
pub use remote::ManageProviders;
pub use sheprd_chat_protocol::providers::*;

use std::{
    io::{BufRead, Read, Write},
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

/// The callback receives progress and short-lived login challenges. A
/// successful return contains the redacted snapshot for the requested profile.
pub fn run(
    binary: &Path,
    request: &Request,
    cancelled: &AtomicBool,
    on_event: impl FnMut(Event),
) -> Result<Snapshot, Error> {
    run_inner(Host::Local(binary), request, cancelled, on_event, None)
}

/// As [run], with a private one-shot channel for Codex paste-back login.
/// Create a fresh channel for each manual operation. After Event::Login,
/// send the pasted callback URL once. Dropping the sender cancels a pending
/// prompt. Never put the callback or login event in shared app state.
pub fn run_with_callback(
    binary: &Path,
    request: &Request,
    cancelled: &AtomicBool,
    on_event: impl FnMut(Event),
    callback: &mpsc::Receiver<String>,
) -> Result<Snapshot, Error> {
    run_inner(
        Host::Local(binary),
        request,
        cancelled,
        on_event,
        Some(callback),
    )
}

enum Host<'a> {
    Local(&'a Path),
    Ssh(&'a ManageProviders),
}

fn run_inner(
    host: Host<'_>,
    request: &Request,
    cancelled: &AtomicBool,
    mut on_event: impl FnMut(Event),
    callback: Option<&mpsc::Receiver<String>>,
) -> Result<Snapshot, Error> {
    let manual = matches!(request.op, Operation::OauthManual { .. });
    if manual && callback.is_none() {
        return Err(Error::Incompatible);
    }

    let stopped =
        || cancelled.load(Ordering::Acquire) || matches!(host, Host::Ssh(grant) if grant.revoked());
    if stopped() {
        return Err(Error::Cancelled);
    }
    let input = request_line(request)?;
    let mut launch = match host {
        Host::Local(binary) => {
            let mut command = crate::new_command(binary);
            command.args(["providers", "--json"]);
            remote::Launch::local(command)
        }
        Host::Ssh(grant) => grant.prepare(request, stopped)?,
    };
    if stopped() {
        return Err(Error::Cancelled);
    }
    let mut child = crate::ssh::ChildGuard(
        launch
            .command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let stdin = child.0.stdin.take().ok_or(Error::Incompatible)?;
    let stdout = child.0.stdout.take().ok_or(Error::Incompatible)?;
    let mut reader = launch.ready(stdout, stopped)?;
    if stopped() {
        return Err(Error::Cancelled);
    }
    let (tx, rx) = mpsc::sync_channel(4);
    // A large paste can block even on a pipe. The controller must
    // still be able to kill a stalled child and read an expiry event.
    let (submit, submissions) = mpsc::sync_channel::<Zeroizing<Vec<u8>>>(1);
    let mut initial = if manual {
        let mut stdin = stdin;
        let errors = tx.clone();
        thread::Builder::new()
            .name("provider-callback".into())
            .spawn(move || {
                for line in std::iter::once(input).chain(submissions) {
                    if let Err(error) = stdin.write_all(&line) {
                        let _ = errors.send(Err(Error::Io(error)));
                        return;
                    }
                }
            })?;
        None
    } else {
        Some((stdin, input))
    };
    thread::Builder::new()
        .name("provider-control".into())
        .spawn(move || {
            // Retain the ordinary request's stdin until the terminal event.
            if let Some((stdin, input)) = &mut initial {
                if let Err(error) = stdin.write_all(input) {
                    let _ = tx.send(Err(Error::Io(error)));
                    return;
                }
                input.zeroize();
            }
            loop {
                let event = read_event(&mut reader);
                let done = !matches!(event, Ok(Event::Progress { .. } | Event::Login { .. }));
                if tx.send(event).is_err() || done {
                    return;
                }
            }
        })?;
    let mut prompted = false;
    let mut submitted = false;
    let deadline = Instant::now() + request.op.helper_timeout() + Duration::from_secs(60);
    loop {
        if stopped() {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        if prompted
            && !submitted
            && manual
            && let Some(channel) = callback
        {
            match channel.try_recv() {
                Ok(input) => {
                    let line = callback_line(input)?;
                    submit.try_send(line).map_err(|_| Error::Incompatible)?;
                    submitted = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => return Err(Error::Cancelled),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Incompatible),
            Ok(_) if stopped() => return Err(Error::Cancelled),
            // Only the reader can report an oversized incoming frame here.
            // A locally rejected request or callback leaves the grant intact.
            Ok(Err(Error::Limit)) => {
                if let Host::Ssh(grant) = host {
                    grant.revoke();
                }
                return Err(Error::Limit);
            }
            Ok(event) => match event? {
                Event::Result { mut snapshot }
                    if snapshot.profile == request.profile
                        && (!matches!(request.op, Operation::Local { .. })
                            || (snapshot.supports_local && snapshot.local.is_some())) =>
                {
                    if matches!(host, Host::Ssh(_)) {
                        if manual && !submitted {
                            return Err(Error::Incompatible);
                        }
                        snapshot.imports.clear();
                    }
                    return Ok(snapshot);
                }
                Event::Result { .. } => return Err(Error::Incompatible),
                Event::Error { code, message } => {
                    return Err(Error::Operation { code, message });
                }
                login @ Event::Login { .. } if manual || matches!(host, Host::Ssh(_)) => {
                    if matches!(host, Host::Ssh(_)) {
                        remote::check_login(&request.op, &login)?;
                    }
                    if prompted {
                        return Err(Error::Incompatible);
                    }
                    prompted = true;
                    on_event(login);
                }
                other => on_event(other),
            },
        }
    }
}

struct RequestLine(Zeroizing<Vec<u8>>);

impl Write for RequestLine {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // Reserve one byte for the newline, including when JSON escaping grows the input.
        if bytes.len() > REQUEST_LIMIT - 1 - self.0.len() {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        let needed = self.0.len() + bytes.len() + 1;
        if needed > self.0.capacity() {
            // Reallocating a Vec directly could leave secret bytes in freed memory.
            let capacity = needed.max(self.0.capacity() * 2).min(REQUEST_LIMIT);
            let mut next = Zeroizing::new(Vec::with_capacity(capacity));
            next.extend_from_slice(&self.0);
            self.0 = next;
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn request_line(value: &impl serde::Serialize) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut line = RequestLine(Zeroizing::new(Vec::with_capacity(512)));
    serde_json::to_writer(&mut line, value).map_err(|error| match error.io_error_kind() {
        Some(std::io::ErrorKind::WriteZero) => Error::Limit,
        _ => Error::Incompatible,
    })?;
    line.0.push(b'\n');
    Ok(line.0)
}

fn callback_line(mut input: String) -> Result<Zeroizing<Vec<u8>>, Error> {
    if input.len() > REQUEST_LIMIT {
        input.zeroize();
        return Err(Error::Limit);
    }
    let mut command = Control::Callback { input };
    let encoded = request_line(&command);
    if let Control::Callback { input } = &mut command {
        input.zeroize();
    }
    encoded
}

fn read_event(reader: &mut impl BufRead) -> Result<Event, Error> {
    let mut line = Zeroizing::new(Vec::new());
    reader
        .take((EVENT_LIMIT + 1) as u64)
        .read_until(b'\n', &mut line)?;
    if line.len() > EVENT_LIMIT {
        return Err(Error::Limit);
    }
    if !line.ends_with(b"\n") {
        return Err(Error::Incompatible);
    }
    let response: Response = serde_json::from_slice(&line).map_err(|_| Error::Incompatible)?;
    if response.version != VERSION {
        return Err(Error::Incompatible);
    }
    Ok(response.event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_requests_and_callbacks_count_the_newline() -> Result<(), Error> {
        let request = |profile: String| request_line(&Request::new(&profile, Operation::Snapshot));
        for encode in [request as fn(String) -> _, callback_line] {
            let mut input = String::from("\n");
            let overhead = encode(input.clone())?.len();
            input.push_str(&"x".repeat(REQUEST_LIMIT - overhead));
            let line = encode(input.clone())?;
            assert_eq!(line.len(), REQUEST_LIMIT);
            assert_eq!(line.last(), Some(&b'\n'));
            assert!(line.capacity() <= REQUEST_LIMIT);
            input.push('x');
            assert!(matches!(encode(input), Err(Error::Limit)));
        }
        Ok(())
    }

    #[test]
    fn refuses_truncated_oversized_and_incompatible_events() {
        let json = r#"{"version":1,"event":"progress","message":"Scanning"}"#;
        assert!(matches!(
            read_event(&mut json.as_bytes()),
            Err(Error::Incompatible)
        ));
        let line = format!("{json}\n");
        assert!(matches!(
            read_event(&mut line.as_bytes()),
            Ok(Event::Progress { .. })
        ));
        assert!(matches!(
            read_event(&mut line.replace('1', "2").as_bytes()),
            Err(Error::Incompatible)
        ));
        assert!(matches!(
            read_event(&mut &vec![0; EVENT_LIMIT + 1][..]),
            Err(Error::Limit)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn local_actions_require_explicit_helper_support_and_state() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let helper = temp.path().join("helper");
        let request = Request::new(
            "simple",
            Operation::Local {
                revision: 0,
                action: LocalAction::Status,
            },
        );
        for (extra, accepted) in [
            ("", false),
            (r#","supports_local":true"#, false),
            (
                r#","supports_local":true,"local":{"total_ram_gb":16,"backends":["GGUF"],"suggestions":[],"results":[],"models":[]}"#,
                true,
            ),
        ] {
            let script = r#"#!/bin/sh
IFS= read -r input || exit 1
case "$input" in *'"kind":"status"'*) ;; *) exit 2 ;; esac
echo '{"version":1,"event":"result","snapshot":{"profile":"simple","revision":0,"catalog":[],"providers":[]EXTRA}}'
"#.replace("EXTRA",extra);
            crate::test_executable::write(&helper, &script, 0o700)?;
            let got = run(&helper, &request, &AtomicBool::new(false), |_| {});
            if accepted {
                assert_eq!(
                    got.ok()
                        .and_then(|v| v.local)
                        .map(|state| state.total_ram_gb),
                    Some(16)
                );
            } else {
                assert!(matches!(got, Err(Error::Incompatible)));
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cancel_a_stalled_helper_after_progress() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let helper = temp.path().join("helper");
        crate::test_executable::write(
            &helper,
            r#"#!/bin/sh
[ "$#" = 2 ] && [ "$1" = providers ] && [ "$2" = --json ] || exit 1
IFS= read -r input || exit 1
case "$input" in *'"key":"fixture-only"'*) ;; *) exit 2 ;; esac
echo '{"version":1,"event":"progress","message":"Connected"}'
IFS= read -r cancellation
"#,
            0o700,
        )?;
        let request = Request::new(
            "sheprd",
            Operation::Test {
                revision: 1,
                draft: Draft {
                    key: Some("fixture-only".into()),
                    ..Draft::default()
                },
            },
        );
        let cancelled = AtomicBool::new(false);
        let result = run(&helper, &request, &cancelled, |event| {
            assert!(matches!(event, Event::Progress { .. }));
            cancelled.store(true, Ordering::Release);
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_mismatched_profile() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let helper = temp.path().join("helper");
        crate::test_executable::write(
            &helper,
            r#"#!/bin/sh
IFS= read -r input || exit 1
echo '{"version":1,"event":"result","snapshot":{"profile":"simple","revision":0,"catalog":[],"providers":[],"default_choice":null}}'
"#,
            0o700,
        )?;
        let request = Request::new("sheprd", Operation::Snapshot);
        assert!(matches!(
            run(&helper, &request, &AtomicBool::new(false), |_| {}),
            Err(Error::Incompatible)
        ));
        Ok(())
    }
}

#[cfg(all(unix, test))]
mod manual_tests {
    use super::*;

    fn request() -> Request {
        Request::new(
            "sheprd",
            Operation::OauthManual {
                revision: 0,
                draft: Draft {
                    kind: "openai-codex".into(),
                    alias: "Fixture".into(),
                    ..Draft::default()
                },
            },
        )
    }

    #[test]
    fn private_callback_after_prompt_only() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let helper = temp.path().join("helper");
        crate::test_executable::write(
            &helper,
            r#"#!/bin/sh
[ "$#" = 2 ] && [ "$1" = providers ] && [ "$2" = --json ] || exit 1
IFS= read -r first || exit 2
case "$first" in *'"op":"oauth_manual"'*) ;; *) exit 3 ;; esac
echo '{"version":1,"event":"login","url":"https://auth.invalid/","code":"","expires_in":60}'
IFS= read -r next || exit 4
[ "$next" = '{"op":"callback","input":"fixture#state"}' ] || exit 5
echo '{"version":1,"event":"result","snapshot":{"profile":"sheprd","revision":1,"catalog":[],"providers":[],"default_choice":null}}'
"#,
            0o700,
        )?;
        let (tx, rx) = mpsc::channel();
        let snapshot = run_with_callback(
            &helper,
            &request(),
            &AtomicBool::new(false),
            |event| {
                assert!(matches!(event, Event::Login { .. }));
                assert!(tx.send("fixture#state".into()).is_ok());
            },
            &rx,
        )?;
        assert_eq!(snapshot.revision, 1);
        assert!(matches!(
            callback_line("x".repeat(REQUEST_LIMIT)),
            Err(Error::Limit)
        ));
        Ok(())
    }

    #[test]
    fn older_helper_never_receives_a_callback() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let helper = temp.path().join("helper");
        crate::test_executable::write(
            &helper,
            r#"#!/bin/sh
IFS= read -r first || exit 1
echo '{"version":1,"event":"error","code":"protocol","message":"unsupported operation"}'
"#,
            0o700,
        )?;
        let (tx, rx) = mpsc::channel();
        assert!(tx.send("fixture".into()).is_ok());
        let outcome = run_with_callback(
            &helper,
            &request(),
            &AtomicBool::new(false),
            |_| panic!("unexpected login"),
            &rx,
        );
        assert!(matches!(outcome,Err(Error::Operation{code,..}) if code=="protocol"));
        assert!(rx.try_recv().is_ok());
        Ok(())
    }

    #[test]
    fn closing_prompt_interrupts_an_idle_manual_helper() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let helper = temp.path().join("helper");
        crate::test_executable::write(
            &helper,
            r#"#!/bin/sh
IFS= read -r first || exit 1
echo '{"version":1,"event":"login","url":"https://auth.invalid/","code":"","expires_in":60}'
IFS= read -r input
"#,
            0o700,
        )?;
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let outcome = run_with_callback(&helper, &request(), &AtomicBool::new(false), |_| {}, &rx);
        assert!(matches!(outcome, Err(Error::Cancelled)));
        Ok(())
    }
}
