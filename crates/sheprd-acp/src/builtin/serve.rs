//! The built-in agent as an ACP server on stdio. One session; each prompt runs
//! as a turn on a thread of its own, so a cancel or a permission answer is
//! read while the turn works.

use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use acp::v1 as wire;
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, bounded, select};
use serde_json::{Value, json};
use sheprd_harness::{
    Conversation, Effort, Error as HarnessError, Input, Item, Mode, Stop, Turn,
    chatgpt::Account,
    openai::{ModelInfo, Responses},
    tools::{Tool, Workspace},
};

use super::host::{AcpHost, Pending, emit};
use crate::{
    harness::out,
    rpc::{self, Inbound, Outbox},
};

const SESSION: &str = "sheprd-builtin";
const MODEL: &str = "model";
const EFFORT: &str = "thought_level";

pub(super) fn run(model: Option<String>) -> Result<()> {
    let (sender, inbound) = bounded(64);
    rpc::spawn_reader(std::io::stdin(), move |message| {
        sender.send(message).is_ok()
    })?;
    let (outbox, _writer) = rpc::spawn_writer(std::io::stdout())?;
    let account = Account::open()?;
    Server::new(Arc::new(Responses::new(account)), outbox, model).serve(&inbound);
    Ok(())
}

/// A finished turn: its prompt, how it ended, and what it hands back.
struct Done {
    prompt: wire::RequestId,
    result: Result<Stop, HarnessError>,
    conversation: Conversation,
    allowed: BTreeSet<Tool>,
}

struct Session {
    workspace: Workspace,
    models: Vec<ModelInfo>,
    model: String,
    effort: Effort,
    mode: Mode,
    /// `None` while a turn holds it.
    conversation: Option<Conversation>,
    allowed: BTreeSet<Tool>,
    cancel: Arc<AtomicBool>,
}

pub(super) struct Server<M> {
    model: Arc<M>,
    outbox: Outbox,
    wanted_model: Option<String>,
    session: Option<Session>,
    pending: Pending,
    done: (Sender<Done>, Receiver<Done>),
}

/// What the server needs of its model client beyond answering.
pub(super) trait Service: sheprd_harness::Model + Send + Sync + 'static {
    fn models(&self) -> Result<Vec<ModelInfo>, HarnessError>;
}

impl Service for Responses {
    fn models(&self) -> Result<Vec<ModelInfo>, HarnessError> {
        Responses::models(self)
    }
}

impl<M: Service> Server<M> {
    pub(super) fn new(model: Arc<M>, outbox: Outbox, wanted_model: Option<String>) -> Self {
        Self {
            model,
            outbox,
            wanted_model,
            session: None,
            pending: Pending::default(),
            done: bounded(1),
        }
    }

    pub(super) fn serve(mut self, inbound: &Receiver<Inbound>) {
        let finished = self.done.1.clone();
        loop {
            select! {
                recv(inbound) -> message => match message {
                    Ok(Inbound::Closed(_)) | Err(_) => break,
                    Ok(message) => self.on_message(message),
                },
                recv(finished) -> done => {
                    if let Ok(done) = done {
                        self.finished(done);
                    }
                }
            }
        }
        if let Some(session) = &self.session {
            session.cancel.store(true, Ordering::Release);
        }
        self.pending.cancel_all();
    }

    fn on_message(&mut self, message: Inbound) {
        match message {
            Inbound::Request { id, method, params } => {
                let result = match method.as_str() {
                    "initialize" => initialized(),
                    "session/new" => self.open(params),
                    "session/prompt" => match self.prompt(id.clone(), params) {
                        // The answer waits for the turn.
                        Ok(()) => return,
                        Err(error) => Err(error),
                    },
                    "session/set_mode" => self.set_mode(&params),
                    "session/set_config_option" => self.set_option(params),
                    _ => Err(wire::Error::method_not_found()),
                };
                self.reply(id, result);
            }
            Inbound::Notification { method, .. } if method == "session/cancel" => {
                if let Some(session) = &self.session {
                    session.cancel.store(true, Ordering::Release);
                }
                self.pending.cancel_all();
            }
            Inbound::Response { id, result } => self.pending.answer(&id, &result),
            Inbound::Notification { .. } | Inbound::Closed(_) => {}
        }
    }

    fn reply(&self, id: wire::RequestId, result: Result<Value, wire::Error>) {
        emit(&self.outbox, out::reply(id, result));
    }

    fn open(&mut self, params: Value) -> Result<Value, wire::Error> {
        let request = serde_json::from_value::<wire::NewSessionRequest>(params)
            .map_err(|_| wire::Error::invalid_params())?;
        let models = self.model.models().map_err(|error| failure(&error))?;
        let model = self
            .wanted_model
            .clone()
            .or_else(|| models.first().map(|model| model.id.clone()))
            .ok_or_else(|| out::failure("This ChatGPT account lists no models."))?;
        let session = Session {
            workspace: Workspace::new(request.cwd),
            models,
            model,
            effort: Effort::default(),
            mode: Mode::default(),
            conversation: Some(Conversation::default()),
            allowed: BTreeSet::new(),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let response = out::opened(SESSION, Some(modes(session.mode)), &options(&session));
        self.session = Some(session);
        response
    }

    fn prompt(&mut self, id: wire::RequestId, params: Value) -> Result<(), wire::Error> {
        let request = serde_json::from_value::<wire::PromptRequest>(params)
            .map_err(|_| wire::Error::invalid_params())?;
        let session = self.session.as_mut().ok_or_else(unknown_session)?;
        let Some(mut conversation) = session.conversation.take() else {
            return Err(out::failure("A turn is already running."));
        };
        conversation.push(Item::User(inputs(&request.prompt)));
        session.cancel.store(false, Ordering::Release);
        let instructions = sheprd_harness::instructions(
            &session.workspace,
            session.mode,
            &chrono::Local::now().format("%Y-%m-%d").to_string(),
        );
        let model = Arc::clone(&self.model);
        let host = AcpHost::new(
            self.outbox.clone(),
            SESSION,
            self.pending.clone(),
            Arc::clone(&session.cancel),
        );
        let (workspace, model_id, effort, mode) = (
            session.workspace.clone(),
            session.model.clone(),
            session.effort,
            session.mode,
        );
        let (mut allowed, cancel) = (
            std::mem::take(&mut session.allowed),
            Arc::clone(&session.cancel),
        );
        let done = self.done.0.clone();
        let spawned = thread::Builder::new()
            .name("builtin-turn".to_owned())
            .spawn(move || {
                let mut host = host;
                let result = Turn {
                    model: model.as_ref(),
                    model_id: &model_id,
                    effort: Some(effort),
                    instructions: &instructions,
                    workspace: &workspace,
                    mode,
                    allowed: &mut allowed,
                    cancel: &cancel,
                }
                .run(&mut conversation, &mut host);
                let _ = done.send(Done {
                    prompt: id,
                    result,
                    conversation,
                    allowed,
                });
            });
        spawned.map_err(|_| out::failure("Could not start the turn."))?;
        Ok(())
    }

    fn finished(&mut self, done: Done) {
        if let Some(session) = &mut self.session {
            session.conversation = Some(done.conversation);
            session.allowed = done.allowed;
        }
        let result = match done.result {
            Ok(stop) => Ok(json!({"stopReason": match stop {
                Stop::EndTurn => "end_turn",
                Stop::MaxSteps => "max_turn_requests",
                Stop::Cancelled => "cancelled",
            }})),
            Err(error) => Err(failure(&error)),
        };
        self.reply(done.prompt, result);
    }

    fn set_mode(&mut self, params: &Value) -> Result<Value, wire::Error> {
        let session = self.session.as_mut().ok_or_else(unknown_session)?;
        let mode = params
            .get("modeId")
            .and_then(Value::as_str)
            .and_then(Mode::parse)
            .ok_or_else(wire::Error::invalid_params)?;
        session.mode = mode;
        Ok(json!({}))
    }

    fn set_option(&mut self, params: Value) -> Result<Value, wire::Error> {
        let session = self.session.as_mut().ok_or_else(unknown_session)?;
        let (option, value) = out::chosen(params).ok_or_else(wire::Error::invalid_params)?;
        match option.as_str() {
            MODEL if session.models.iter().any(|model| model.id == value) => {
                session.model = value;
            }
            EFFORT => {
                session.effort = Effort::parse(&value).ok_or_else(wire::Error::invalid_params)?;
            }
            _ => return Err(wire::Error::invalid_params()),
        }
        Ok(json!({"configOptions": options(session)}))
    }
}

fn initialized() -> Result<Value, wire::Error> {
    let capabilities = wire::AgentCapabilities::new().prompt_capabilities(
        wire::PromptCapabilities::new()
            .image(true)
            .embedded_context(true),
    );
    out::to_value(
        &wire::InitializeResponse::new(acp::ProtocolVersion::V1).agent_capabilities(capabilities),
    )
}

fn modes(current: Mode) -> wire::SessionModeState {
    wire::SessionModeState::new(
        current.id(),
        Mode::ALL
            .into_iter()
            .map(|mode| wire::SessionMode::new(mode.id(), mode.name()))
            .collect(),
    )
}

fn options(session: &Session) -> Vec<wire::SessionConfigOption> {
    vec![
        out::select(
            MODEL,
            "Model",
            wire::SessionConfigOptionCategory::Model,
            &session.model,
            session
                .models
                .iter()
                .map(|model| (model.id.clone(), model.name.clone(), None)),
        ),
        out::select(
            EFFORT,
            "Thinking",
            wire::SessionConfigOptionCategory::ThoughtLevel,
            session.effort.as_str(),
            Effort::ALL
                .into_iter()
                .map(|effort| (effort.as_str().to_owned(), effort.label().to_owned(), None)),
        ),
    ]
}

/// A prompt's blocks as what the model reads.
pub(super) fn inputs(prompt: &[wire::ContentBlock]) -> Vec<Input> {
    prompt
        .iter()
        .filter_map(|block| match block {
            wire::ContentBlock::Text(text) => Some(Input::Text(text.text.clone())),
            wire::ContentBlock::Image(image) => Some(Input::Image {
                media_type: image.mime_type.clone(),
                data: image.data.clone(),
            }),
            wire::ContentBlock::Resource(resource) => match &resource.resource {
                wire::EmbeddedResourceResource::TextResourceContents(file) => {
                    Some(Input::Text(out::embedded_file(&file.uri, &file.text)))
                }
                _ => None,
            },
            wire::ContentBlock::ResourceLink(link) => Some(Input::Text(format!(
                "(attached: {})",
                out::file_path(&link.uri)
            ))),
            _ => None,
        })
        .collect()
}

fn unknown_session() -> wire::Error {
    out::failure("Start a session first.")
}

/// How a failure reads in the chat. A sign-in problem becomes the chat's
/// own sign-in prompt.
pub(super) fn failure(error: &HarnessError) -> wire::Error {
    match error {
        HarnessError::SignedOut | HarnessError::Expired => out::sign_in(format!(
            "{error}. Run `sheprd-acp builtin login` in a terminal."
        )),
        HarnessError::UsageLimit => out::failure(
            "The ChatGPT plan's usage limit is reached. See https://chatgpt.com/settings/usage.",
        ),
        other => {
            let mut message = other.to_string();
            let mut source = std::error::Error::source(other);
            while let Some(cause) = source {
                message.push_str(&format!(": {cause}"));
                source = cause.source();
            }
            out::failure(message)
        }
    }
}
