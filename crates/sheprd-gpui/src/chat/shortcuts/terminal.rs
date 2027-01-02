//! `/terminal`: a shell below the chat, as the window's Split Down opens it.

use super::{ChatPane, Menu, SheprdWindow, slash_query};
use crate::controls::Command;
use gpui::{Context, Window};

pub(in crate::chat) const COMMAND: &str = "terminal";

/// Whether the draft is the command itself.
pub(in crate::chat) fn asked(draft: &str) -> bool {
    draft.trim().strip_prefix('/') == Some(COMMAND)
}

/// Whether `draft` still leads to the command, or is empty.
pub(super) fn offered(draft: &str) -> bool {
    draft.is_empty() || slash_query(draft).is_some_and(|typed| COMMAND.starts_with(typed))
}

impl SheprdWindow {
    pub(in crate::chat) fn open_chat_terminal(
        &mut self,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self
            .chats
            .pane(pane_id)
            .and_then(|pane| pane.composer.clone())
        else {
            return;
        };
        // A stale click must never clear a draft that has moved on.
        let draft = input.read(cx).text().to_owned();
        if !offered(&draft) && !asked(&draft) {
            return;
        }
        if self
            .chats
            .pane(pane_id)
            .is_some_and(|pane| pane.long_form.open)
        {
            self.toggle_chat_long_form(pane_id, window, cx);
        }
        if self
            .chats
            .pane(pane_id)
            .and_then(|pane: &ChatPane| pane.menu.as_ref())
            == Some(&Menu::Shortcuts)
        {
            self.toggle_chat_shortcuts(pane_id, window, cx);
        }
        if let Some(pane) = self.chats.pane_mut(pane_id) {
            pane.palette.inline_category = None;
            pane.completion = 0;
        }
        input.update(cx, |input, cx| input.clear(cx));
        // The split goes beside the pane holding the keyboard: this chat's,
        // even when a click on its menu took the keyboard away.
        let focus = input.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.command(Command::SplitDown, window, cx);
    }
}
