//! Running a shell command in the workspace.

use std::{
    io::Read,
    process::{Child, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, bounded};
use serde_json::Value;

use super::{OUTPUT_LIMIT, Outcome, Workspace, clip};

const DEFAULT_TIMEOUT: u64 = 120;
const MAX_TIMEOUT: u64 = 600;
/// What is kept of each stream while the command runs.
const CAPTURE_LIMIT: usize = 4 * 1024 * 1024;
/// How long output is still read after the command ended.
const DRAIN: Duration = Duration::from_secs(1);

pub(super) fn run(workspace: &Workspace, args: &Value, cancel: &AtomicBool) -> Outcome {
    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return Outcome::failed("command is required.");
    };
    let timeout = args
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TIMEOUT)
        .clamp(1, MAX_TIMEOUT);
    let mut child = match spawn(workspace, command) {
        Ok(child) => child,
        Err(error) => return Outcome::failed(format!("Could not start the shell: {error}")),
    };
    let stdout = child.stdout.take().map(capture);
    let stderr = child.stderr.take().map(capture);
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ended::Exited(status.code()),
            Ok(None) => {}
            Err(error) => break Ended::Lost(error),
        }
        if cancel.load(Ordering::Acquire) {
            stop(&mut child);
            break Ended::Cancelled;
        }
        if Instant::now() >= deadline {
            stop(&mut child);
            break Ended::TimedOut;
        }
        thread::sleep(Duration::from_millis(50));
    };
    // A command can leave something running in the background that holds
    // its output open; wait a moment for the rest, then take what came.
    let drained = Instant::now() + DRAIN;
    let read = |capture: Option<Capture>| capture.map(|c| c.take(drained)).unwrap_or_default();
    let (out, err) = (read(stdout), read(stderr));
    let mut output = out;
    if !err.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&err);
    }
    let mut output = clip(&output, OUTPUT_LIMIT);
    let failed = match ended {
        Ended::Exited(Some(0)) => false,
        Ended::Exited(Some(code)) => {
            output.push_str(&format!("\n[exit code {code}]"));
            true
        }
        Ended::Exited(None) => {
            output.push_str("\n[ended by a signal]");
            true
        }
        Ended::TimedOut => {
            output.push_str(&format!("\n[stopped after {timeout} seconds]"));
            true
        }
        Ended::Cancelled => {
            output.push_str("\n[stopped: the turn was cancelled]");
            true
        }
        Ended::Lost(error) => {
            output.push_str(&format!("\n[could not wait for the command: {error}]"));
            true
        }
    };
    if output.trim().is_empty() {
        output = "(no output)".to_owned();
    }
    Outcome { output, failed }
}

enum Ended {
    Exited(Option<i32>),
    TimedOut,
    Cancelled,
    Lost(std::io::Error),
}

fn spawn(workspace: &Workspace, command: &str) -> std::io::Result<Child> {
    #[cfg(unix)]
    let mut process = {
        let mut process = sheprd_client::new_command("/bin/sh");
        process.arg("-c").arg(command);
        // Its own group, so stopping it stops what it started too.
        std::os::unix::process::CommandExt::process_group(&mut process, 0);
        process
    };
    #[cfg(windows)]
    let mut process = {
        let mut process = sheprd_client::new_command("cmd.exe");
        process.arg("/C").arg(command);
        process
    };
    process
        .current_dir(workspace.root())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// One of the command's output streams, read on a thread of its own.
struct Capture {
    bytes: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

impl Capture {
    /// What was read, once the stream ended or at `deadline`.
    fn take(self, deadline: Instant) -> String {
        let _ = self.done.recv_deadline(deadline);
        let bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn capture(mut stream: impl Read + Send + 'static) -> Capture {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let (sender, done) = bounded(1);
    let kept = Arc::clone(&bytes);
    thread::spawn(move || {
        let mut buffer = [0; 8192];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                    // Past the limit it keeps reading, so the command never
                    // blocks on a full pipe, but keeps nothing more.
                    let room = CAPTURE_LIMIT.saturating_sub(kept.len());
                    kept.extend_from_slice(&buffer[..read.min(room)]);
                }
            }
        }
        let _ = sender.send(());
    });
    Capture { bytes, done }
}

fn stop(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}
