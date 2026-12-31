//! Sheprd's built-in agent: a turn loop of its own, its own tools, and model
//! services reached directly, without another agent's program in between.
//!
//! It signs in only where the service allows a third-party app to: ChatGPT
//! through OpenAI's "Sign in with ChatGPT". It never reads another program's
//! saved sign-in. `sheprd-acp` serves it to chats over ACP, so everything a
//! chat already does (transcript, threads, permissions, the phone) applies.
//!
//! Everything here blocks; callers run it on threads of their own.

pub mod chatgpt;
mod conversation;
mod error;
mod http;
mod model;
pub mod openai;
mod prompt;
mod sse;
#[cfg(test)]
mod test_server;
pub mod tools;
mod turn;

pub use conversation::{Conversation, Input, Item};
pub use error::{Error, Result};
pub use model::{Effort, Event, Model, Request, ToolSpec, Usage};
pub use prompt::instructions;
pub use turn::{Host, Mode, Permit, Stop, ToolRun, Turn};
