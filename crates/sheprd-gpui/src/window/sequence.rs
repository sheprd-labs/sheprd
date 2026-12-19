// i18n: migrated
//! Running a `[sequences]` entry: its first step at once, and each later
//! step once the window has settled from the one before. So `new_tab` and
//! then `text:claude\r` types into the new tab, not the one it left.

use super::{Flash, SheprdWindow};
use crate::{core_terminals::CoreTerminalView, i18n::fl, keymap::Step};
use gpui::{App, Context, Entity, Window};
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

/// Where the next step goes once the window has settled.
enum Target {
    /// A command, which the window runs.
    Window,
    /// Text for a herdr-core terminal.
    Core(Entity<CoreTerminalView>),
    /// Text for Herdr 1's focused pane.
    Herdr,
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
        let Some(run) = self.sequence.as_ref() else {
            return;
        };
        let Some(step) = run.steps.get(run.next).cloned() else {
            self.sequence = None;
            return;
        };
        let waiting_on_person = self.menu.page.is_some();
        let target = self.step_target(&step, window, cx);
        let Some(run) = self.sequence.as_mut() else {
            return;
        };
        if waiting_on_person {
            run.deadline = now + SETTLE;
            return;
        }
        let Some(target) = target else {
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
        };
        run.next += 1;
        run.deadline = now + SETTLE;
        if run.next == run.steps.len() {
            self.sequence = None;
        }
        match (step, target) {
            (Step::Command(command), _) => self.command(command, window, cx),
            (Step::Text(text), Target::Core(view)) => view.read(cx).type_text(text),
            (Step::Text(text), _) => {
                self.send(ClientPaneInputEvent::TextCommit(text), cx);
            }
        }
        cx.notify();
    }

    /// Where `step` goes once the last step has finished what it started:
    /// no tab, chat, or herdr-core terminal still opening. None while the
    /// window is still settling, or no terminal can take the text.
    fn step_target(&self, step: &Step, window: &Window, cx: &App) -> Option<Target> {
        if self.chat_starting() || self.script_slot_busy() || self.core_terminals.settling() {
            return None;
        }
        match step {
            Step::Command(_) => (!self.herdr_settling()).then_some(Target::Window),
            Step::Text(_) => self.text_target(window, cx),
        }
    }

    /// Whether Herdr 1 is connected but its focused pane does not take
    /// input yet, as after a new tab. Without Herdr 1, nothing waits on it.
    fn herdr_settling(&self) -> bool {
        self.endpoints[self.selected_endpoint]
            .connection
            .handle
            .is_some()
            && !self.input_ready()
    }

    /// The terminal that holds the keyboard: a herdr-core view, the
    /// herdr-core terminal of a focused chat, or Herdr 1's focused pane once
    /// it takes input. A herdr-core chat never sends its text to Herdr 1.
    fn text_target(&self, window: &Window, cx: &App) -> Option<Target> {
        if let Some(view) = self.core_terminals.focused_view(window, cx) {
            return Some(Target::Core(view));
        }
        if let Some(pane) = self.focused_core_chat(window, cx) {
            return self.core_terminals.view_of(pane).map(Target::Core);
        }
        self.input_ready().then_some(Target::Herdr)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
