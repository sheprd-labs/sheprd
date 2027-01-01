//! Private stdio ACP server. Exactly one session per worker. The parent
//! remains responsible for chat history, permission UI and process lifetime.

// keep-sorted start
mod children;
mod continuity;
mod effects;
mod host;
mod jobs;
mod journal;
mod mcp;
mod output;
mod routing;
mod session;
mod tools;
// keep-sorted end

use std::{io::Read, process::ExitCode, time::Duration};

use acp::v1 as wire;
use moonkit_llm::ReasoningEffort;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    harness::{out, steer},
    providers,
    rpc::{self, Inbound},
};

use host::Host;
use output::Outbox;
use session::Session;
pub(super) use session::inventory;

type Response = Result<Value, wire::Error>;
const MAX_INPUT: u64 = 32 * 1024 * 1024;

pub(super) fn run() -> ExitCode {
    crate::memory::bound();
    match stdio() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("Could not communicate with the Moltis worker");
            ExitCode::FAILURE
        }
    }
}

fn stdio() -> crate::Result<()> {
    let (send, receive) = mpsc::channel(8);
    rpc::spawn_lines(std::io::stdin(), "moltis-requests", move |line| {
        let request = match line {
            rpc::Lines::End(_) => return false,
            rpc::Lines::Line(line) => rpc::classify(line),
            rpc::Lines::Long(reader) => {
                let mut bytes = Vec::new();
                if reader.take(MAX_INPUT + 1).read_to_end(&mut bytes).is_err()
                    || bytes.len() as u64 > MAX_INPUT
                {
                    return false;
                }
                rpc::classify(&bytes)
            }
        };
        request.is_none_or(|message| send.blocking_send(message).is_ok())
    })?;
    let (output, writer) = Outbox::spawn(std::io::stdout())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async move {
        // A broken output pipe also ends a provider stuck waiting for input.
        tokio::select! {
            biased;
            ()=output.disconnected()=>Err(crate::Error::AgentEnded),
            result=providers::with_session(serve(receive,output.clone()))=>result,
        }
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    let _ = writer.join();
    result
}

async fn serve(mut input: mpsc::Receiver<Inbound>, output: Outbox) -> crate::Result<()> {
    let mut initialized = false;
    let mut active: Option<Session> = None;
    // glibc walks every arena on trim. Reuse the freed pages during a
    // burst, then return them once after the worker goes quiet.
    let mut trim_pending = false;
    loop {
        let message = tokio::select! {
            biased;
            incoming = input.recv() => incoming,
            () = tokio::time::sleep(Duration::from_millis(100)), if trim_pending => {
                trim_pending = false;
                crate::memory::release();
                continue;
            }
        };
        let Some(message) = message else { break };
        if let Inbound::Notification { method, params } = &message
            && method == crate::project::STOP_METHOD
            && let Some(jobs) = active.as_ref().and_then(|s| s.jobs.as_ref())
            && let Some(card) = params["callId"].as_str()
        {
            jobs.stop(card).await;
            continue;
        }
        let Inbound::Request { id, method, params } = message else {
            continue;
        };
        let result = match method.as_str() {
            "initialize" if !initialized => {
                initialized = true;
                out::initialized()
            }
            "session/new" | "session/load" if initialized && active.is_none() => {
                Session::open(params, method == "session/load", &output)
                    .await
                    .map(|(session, result)| {
                        active = Some(session);
                        result
                    })
            }
            "session/prompt" | "session/set_config_option" | "session/set_model" => {
                let Some(session) = active.as_mut().filter(|s| params["sessionId"] == s.id) else {
                    output.respond(&id, Err(wire::Error::invalid_params()))?;
                    continue;
                };
                if method == "session/prompt" {
                    prompt(session, params, &mut input, &output).await
                } else {
                    session.choose(params, method == "session/set_model")
                }
            }
            _ => Err(wire::Error::method_not_found()),
        };
        let loaded = method == "session/load" && result.is_ok();
        output.respond(&id, result)?;
        if cfg!(all(target_os = "linux", target_env = "gnu")) && method == "session/prompt" {
            trim_pending = true;
        }
        // Wake and handoff can discard replay updates until the load
        // response. Send current warnings and title after that boundary.
        if loaded && let Some(session) = &active {
            let host = Host::new(&session.id, &session.state.cwd, &output);
            if let Some(warning) = session.effects.warning() {
                host.warning(warning);
            }
            if let Some(title) = &session.state.title {
                host.title(title.clone());
            }
        }
    }
    Ok(())
}

async fn prompt(
    session: &mut Session,
    params: Value,
    input: &mut mpsc::Receiver<Inbound>,
    output: &Outbox,
) -> Response {
    let request: wire::PromptRequest =
        serde_json::from_value(params).map_err(|_| wire::Error::invalid_params())?;
    let message = session::message(request.prompt)?;
    let id = session.id.clone();
    let cwd = session.state.cwd.clone();
    let mut host = Host::new(&id, &cwd, output);
    host.jobs = session.jobs.clone();
    host.effects = Some(session.effects.clone());
    host.resumed = session.resumed;
    let result = drive(session, message, &host, input, output).await;
    let saved = host.continuation.recover(session);
    // A chosen Stop is final. A lost parent or broken pipe leaves the
    // display-only suffix for the next helper.
    if result
        .as_ref()
        .is_ok_and(|r| r["stopReason"] == "cancelled")
        && host.journal.discard(&session.path).is_err()
    {
        host.warning("Could not clear the interrupted reply from private storage.");
    }
    if let Some(warning) = session.effects.warning() {
        host.warning(warning);
    } else if saved {
        host.notice(continuity::INTERRUPTED);
    }
    host.finish(session);
    result
}

async fn drive(
    session: &mut Session,
    message: moonkit_llm::ChatMessage,
    host: &Host<'_>,
    input: &mut mpsc::Receiver<Inbound>,
    output: &Outbox,
) -> Response {
    let turn = routing::complete(session, message, host);
    tokio::pin!(turn);
    loop {
        tokio::select! {
            biased;
            incoming = input.recv() => match incoming {
                Some(Inbound::Response {id, result}) => {
                    if host.answer(id, &result).is_break() {
                        break Ok(json!({"stopReason":"cancelled"}));
                    }
                }
                Some(Inbound::Notification { method, params }) if method == crate::project::STOP_METHOD => {
                    if let Some(card) = params["callId"].as_str() {
                        host.children.stop(card);
                        if let Some(jobs)=&host.jobs {
                            jobs.stop(card).await;
                        }
                    }
                }
                Some(Inbound::Notification { method, params })
                    if method == "session/cancel" && params["sessionId"] == host.id => {
                        break Ok(json!({"stopReason":"cancelled"}));
                    }
                Some(Inbound::Request { id, method, params }) => {
                    let result = if method == steer::METHOD {
                        host.queue(params)
                    } else {
                        Err(out::failure("Wait for the current turn to finish"))
                    };
                    output.respond(&id, result).map_err(|_| wire::Error::internal_error())?;
                }
                None | Some(Inbound::Closed(_)) => break Err(wire::Error::internal_error()),
                _ => {}
            },
            result = &mut turn => break result,
        }
    }
}
