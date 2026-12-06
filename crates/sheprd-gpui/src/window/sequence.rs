// i18n: migrated
//! Running a `[sequences]` entry: its first step at once, and each later
//! step once the window has settled from the one before. So `new_tab` and
//! then `text:claude\r` types into the new tab, not the one it left.

use super::{Flash, SheprdWindow};
use crate::{i18n::fl, keymap::Step};
use gpui::{Context, Window};
use sheprd_client::protocol::ClientPaneInputEvent;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// How long a step waits for the window to settle before the run stops.
/// A dialog the person is answering does not count against it.
const SETTLE: Duration = Duration::from_secs(10);

/// A sequence partway through.
pub(crate) struct Run {
    name: String,
    steps: Arc<[Step]>,
    /// The index of the step still to run.
    next: usize,
    deadline: Instant,
}

impl SheprdWindow {
    /// Starts the sequence at `index` in the keymap that bound it. Another
    /// press is refused while a sequence runs, so two runs never mix steps.
    pub(crate) fn start_sequence(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sequence) = self.keymap().sequence(index).cloned() else {
            return;
        };
        if let Some(run) = &self.sequence {
            let text = fl!("commands-sequence-busy", name = run.name.clone());
            self.show_flash(Flash::hint(text), cx);
            return;
        }
        self.sequence = Some(Run {
            name: sequence.name,
            steps: sequence.steps,
            next: 0,
            deadline: Instant::now() + SETTLE,
        });
        self.advance_sequence(window, cx);
    }

    /// Runs the next step once the window has settled; called each frame.
    pub(super) fn advance_sequence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let waiting_on_person = self.menu.page.is_some();
        let settled = self.sequence_settled();
        let Some(run) = self.sequence.as_mut() else {
            return;
        };
        if waiting_on_person {
            run.deadline = now + SETTLE;
            return;
        }
        if !settled {
            if now >= run.deadline {
                let text = fl!(
                    "commands-sequence-stopped",
                    name = run.name.clone(),
                    step = run.next + 1
                );
                self.sequence = None;
                self.show_flash(Flash::warning(text), cx);
            }
            return;
        }
        let Some(step) = run.steps.get(run.next).cloned() else {
            self.sequence = None;
            return;
        };
        run.next += 1;
        run.deadline = now + SETTLE;
        if run.next == run.steps.len() {
            self.sequence = None;
        }
        match step {
            Step::Command(command) => self.command(command, window, cx),
            Step::Text(text) => self.type_sequence_text(text, window, cx),
        }
        cx.notify();
    }

    /// Whether the last step has finished what it started: no tab, chat, or
    /// herdr-core terminal still opening, and the focused pane taking input.
    fn sequence_settled(&self) -> bool {
        self.input_ready()
            && !self.chat_starting()
            && !self.script_slot_busy()
            && !self.core_terminals.settling()
    }

    /// Types `text` into the herdr-core view holding the keyboard, else into
    /// the focused Herdr pane.
    fn type_sequence_text(&mut self, text: String, window: &Window, cx: &mut Context<Self>) {
        if let Some(view) = self.core_terminals.focused_view(window, cx) {
            view.read(cx).type_text(text);
            return;
        }
        self.send(ClientPaneInputEvent::TextCommit(text), cx);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
