//! Rail tooltips and status wording for collapsed workspace and agent marks.

use crate::{config::Theme, i18n::fl, sidebar::agents::status_text};
use gpui::{AnyView, App, AppContext, SharedString, Window};
use sheprd_client::protocol::AgentStatus;

/// The status word a tooltip names, none for an unknown status.
pub(super) fn status_word(status: AgentStatus) -> Option<String> {
    (status != AgentStatus::Unknown).then(|| status_text(status))
}

/// An agent's status word: its integration's state label when it set one.
/// Its labels name the status the daemon reported, so one `shown` from its
/// chat instead has its own word.
pub(super) fn agent_status_word(
    agent: &crate::sidebar::Listed<'_>,
    shown: AgentStatus,
) -> Option<String> {
    let fallback = status_word(shown).unwrap_or_default();
    if shown != agent.status() {
        return (!fallback.is_empty()).then_some(fallback);
    }
    let word = agent.state_label(&fallback).into_owned();
    (!word.is_empty()).then_some(word)
}

/// A workspace's status word, saying so when its notifications are muted.
pub(super) fn muted_word(status: Option<String>, muted: bool) -> Option<String> {
    let muted = muted.then(|| fl!("sidebar-spoken-muted"));
    match (status, muted) {
        (Some(status), Some(muted)) => Some([status, muted].join(&fl!("sidebar-spoken-separator"))),
        (status, muted) => status.or(muted),
    }
}

/// A rail mark's tooltip: what the expanded row would have spelled out.
/// `status` is the word for the mark's status: an agent's own state label
/// when its integration set one.
pub(in crate::sidebar) fn describe(
    host: Option<&str>,
    name: &str,
    place: Option<&str>,
    status: Option<&str>,
) -> SharedString {
    let mut text = match place {
        Some(place) => fl!("sidebar-rail-in", name = name, place = place),
        None => name.to_owned(),
    };
    if let Some(status) = status {
        text = fl!("sidebar-rail-status", text = text, status = status);
    }
    if let Some(host) = host {
        text = fl!("sidebar-rail-host", host = host, text = text);
    }
    text.into()
}

#[derive(Clone, Copy)]
pub(super) struct Hint {
    foreground: u32,
    surface: u32,
}

impl Hint {
    pub(super) fn new(theme: &Theme) -> Self {
        Self {
            foreground: theme.foreground,
            surface: theme.surface,
        }
    }

    pub(super) fn with(
        self,
        text: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        move |_, cx| {
            cx.new(|_| crate::usage::Hint {
                text: text.clone(),
                foreground: self.foreground,
                surface: self.surface,
            })
            .into()
        }
    }
}
