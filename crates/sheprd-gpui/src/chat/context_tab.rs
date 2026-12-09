//! Opens a browser tab or a chat according to the focused group.

use super::chats::ChatPane;
use crate::{SheprdWindow, browser::Shown, controls::Command};
use gpui::{App, Context, Global, Window};
use sheprd_chat_protocol::{Agent, OptionCategory, Settings};

struct LastPromptModel(Agent, Settings);

impl Global for LastPromptModel {}

fn model_only(agent: Agent, transcript: &sheprd_chat_protocol::Transcript) -> LastPromptModel {
    let model = transcript.option(OptionCategory::Model);
    let mut settings = Settings::of(agent, transcript);
    settings
        .options
        .retain(|option| model.is_some_and(|model| model.id == option.id));
    settings.mode = None;
    settings.auto_accept = false;
    LastPromptModel(agent, settings)
}

impl ChatPane {
    pub(super) fn record_prompt_sent(&mut self, cx: &mut App) {
        let transcript = self.session.transcript();
        let agent = transcript
            .harnesses
            .as_ref()
            .and_then(|harnesses| harnesses.current)
            .or_else(|| {
                Agent::ALL
                    .iter()
                    .copied()
                    .find(|agent| agent.display_name() == transcript.agent)
            });
        if let Some(agent) = agent {
            cx.set_global(model_only(agent, transcript));
        }
        let used = std::mem::take(&mut self.pending_shortcut_uses);
        if !used.is_empty() {
            crate::text_shortcuts::Store::record_uses(cx, &used);
        }
    }
}

impl SheprdWindow {
    pub(crate) fn open_context_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.zoomed_tab(cx).filter(|tab| !tab.place.is_editor())
            && let Some(slot) = self
                .group_slots()
                .into_iter()
                .find(|slot| self.group_shown(slot.id, cx) == Shown::Page(tab.id))
        {
            self.open_browser_tab_in(slot.id, window, cx);
            return;
        }
        let Some(group) = self.ensure_layout().map(|layout| layout.active()) else {
            return self.command(Command::Tab, window, cx);
        };
        let current = self
            .chats
            .panes()
            .find(|pane| {
                pane.focused_handle(window, cx).is_some() && self.chats.shown(&pane.target.pane_id)
            })
            .and_then(|pane| {
                let (agent, _) = self.like_chat(&pane.target.pane_id)?;
                Some(model_only(agent, pane.session.transcript()))
            });
        let remembered = cx.try_global::<LastPromptModel>().or(current.as_ref());
        let agents = self.probed_chat_agents();
        let allowed = |agent: Agent| agents.as_ref().is_none_or(|agents| agents.contains(&agent));
        let remembered = remembered.filter(|model| allowed(model.0));
        let preferred = remembered
            .map(|model| model.0)
            .or_else(|| self.chats.last_started.filter(|agent| allowed(*agent)))
            .or_else(|| {
                self.suggested_chat_agent(
                    agents.as_deref().unwrap_or_default(),
                    std::time::SystemTime::now(),
                )
                .map(|pick| pick.chosen)
            });
        let Some(agent) = preferred.filter(|_| self.may_start_chat()) else {
            return self.command(Command::Tab, window, cx);
        };
        let settings = remembered.map(|model| model.1.clone());
        let started = if let Some(tab) = self.core_chat_group_tab(Some(group), cx) {
            self.start_core_chat_in_tab_with_settings(
                agent,
                tab,
                Some(group),
                settings.as_ref(),
                cx,
            )
        } else if self.kept_in_front().is_some() {
            self.start_kept_core_chat(agent, settings.as_ref(), Some(group), true, cx)
        } else {
            let started = self.start_chat(agent, None, settings.as_ref());
            if started.is_ok() {
                self.expect_new_tab_in(group);
            }
            started
        };
        if let Err(error) = started {
            self.flash_chat_error(&error, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
