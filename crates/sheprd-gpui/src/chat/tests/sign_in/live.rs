//! Continue the real Models settings test using the same private home, with
//! the provider's final bytes gated on a GPUI frame containing the first ones.
use super::*;
use crate::chat::start::launch_env;
use sheprd_chat_protocol::{self as chat, EndpointId, OptionCategory};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    path::Path,
    process::{Child, Stdio},
};

mod downgrade;
mod reboot;
mod restart;

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn stream_answer(listener: TcpListener, finish: mpsc::Receiver<()>) {
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with("POST /v1/chat/completions "));
    let mut length = None;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        assert!(!lower.starts_with("authorization:"));
        if let Some(n) = lower.strip_prefix("content-length:") {
            length = Some(n.trim().parse::<usize>().unwrap());
        }
    }
    let mut body = vec![0; length.unwrap()];
    reader.read_exact(&mut body).unwrap();
    let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(request["model"], "fixture-b");
    assert_eq!(request["stream"], true);
    assert!(request["messages"].to_string().contains("test my setup"));
    let mut stream = reader.into_inner();
    stream
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let delta = |text: &str| serde_json::json!({"choices":[{"index":0,"delta":{"content":text}}]});
    write!(stream, "data: {}\n\n", delta("First")).unwrap();
    finish.recv_timeout(WAIT).unwrap();
    let stop = serde_json::json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
    write!(
        stream,
        "data: {}\n\ndata: {stop}\n\ndata: [DONE]\n\n",
        delta(" answer")
    )
    .unwrap();
}

fn endpoint_path(root: &Path, endpoint: &EndpointId) -> PathBuf {
    let dir = chat::endpoint_dir_with(|key| {
        (key == "XDG_STATE_HOME").then(|| root.join("state").into_os_string())
    })
    .unwrap();
    chat::endpoint_path(&dir, endpoint)
}

fn launch(root: &Path, endpoint: &EndpointId, resume: Option<&str>) -> Worker {
    launch_in_thread(root, endpoint, resume, None)
}

fn launch_in_thread(
    root: &Path,
    endpoint: &EndpointId,
    resume: Option<&str>,
    thread: Option<chat::thread::ThreadId>,
) -> Worker {
    let mut command = sheprd_client::new_command(root.join("sheprd-acp"));
    command
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root)
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .envs(launch_env(chat::Agent::Moltis, &Default::default()))
        .env(chat::ENDPOINT_ENV, endpoint.as_str())
        .args(["--headless", "--no-gateway"]);
    if let Some(id) = resume {
        command.args(["--resume", id]);
        if let Some(thread) = thread {
            command.arg("--thread").arg(thread.to_string());
        }
    }
    let mut worker = Worker(command.arg("moltis").stdin(Stdio::null()).spawn().unwrap());
    let path = endpoint_path(root, endpoint);
    wait_until(|| {
        assert!(worker.0.try_wait().unwrap().is_none());
        path.exists()
    });
    worker
}

pub(crate) fn verify_moltis_chat(
    cx: &mut TestAppContext,
    root: &Path,
    listener: TcpListener,
    choice: &str,
) {
    let endpoint = EndpointId::random();
    let path = endpoint_path(root, &endpoint);
    let _worker = launch(root, &endpoint, None);
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    wait_until(|| {
        overlay::poll_path(&view, path.clone(), cx);
        view.read_with(cx, |w, _| {
            w.chats.pane("w1:p1").is_some_and(|p| {
                let t = p.session.transcript();
                t.status == Status::Idle
                    && t.session.is_some()
                    && t.current_choice(OptionCategory::Model) == Some(choice)
            })
        })
    });
    type_in(&view, "test my setup", cx);
    view.update(cx, |w, cx| {
        let pane = w.chats.pane_mut("w1:p1").unwrap();
        assert!(pane.request_models(None, Instant::now()));
        assert!(pane.updating_models());
        w.send_chat_composer("w1:p1", cx);
    });
    wait_until(|| {
        overlay::poll_path(&view, path.clone(), cx);
        view.read_with(cx, |w, _| {
            let pane = w.chats.pane("w1:p1").unwrap();
            pane.model_warning().is_none()
                && pane
                    .session
                    .transcript()
                    .current_choice(OptionCategory::Model)
                    == Some(choice)
        })
    });
    assert_eq!(composer_text(&view, cx), "test my setup");
    let (finish, rx) = mpsc::channel();
    let provider = std::thread::spawn(move || stream_answer(listener, rx));
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    let mut arrived = |status, text: &str| {
        overlay::poll_path(&view, path.clone(), cx);
        cx.debug_bounds("chat-prose").is_some()
            && view.read_with(cx, |w, _| {
                let t = w.chats.pane("w1:p1").unwrap().session.transcript();
                t.status == status
                    && t.entries
                        .iter()
                        .any(|e| matches!(&e.kind,EntryKind::Agent{text:s} if s==text))
            })
    };
    wait_until(|| arrived(Status::Working, "First"));
    finish.send(()).unwrap();
    wait_until(|| arrived(Status::Idle, "First answer"));
    provider.join().unwrap();
}
