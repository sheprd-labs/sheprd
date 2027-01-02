//! A one-use return path to the helper that issued this Codex challenge.
//! The helper owns the state check and token exchange. No callback belongs
//! in the draft, settings snapshot, clipboard history or chat transcript.
use super::{Operation, SettingsWindow, fl, ui};
use crate::search_input::SearchInput;
use gpui::{prelude::*, *};
use std::{sync::mpsc, time::Instant};
use zeroize::Zeroize;

pub(super) struct Callback {
    pub(super) input: Entity<SearchInput>,
    sender: mpsc::Sender<String>,
}

impl SettingsWindow {
    pub(super) fn start_manual(&mut self, cx: &mut Context<Self>) {
        let (Some(form), Some(saved)) = (&self.models.form, &self.models.saved) else {
            return;
        };
        if form.preset.kind != "openai-codex" || form.preset.auth != "oauth" {
            return;
        }
        let Some(draft) = form.draft(cx) else {
            self.models.notice = Some(fl!("settings-models-unsafe-text"));
            cx.notify();
            return;
        };
        if draft.alias.is_empty() || draft.endpoint != form.preset.endpoint {
            self.models.notice = Some(fl!("settings-models-incomplete"));
            cx.notify();
            return;
        }
        self.run_models(
            Operation::OauthManual {
                revision: saved.revision,
                draft,
            },
            cx,
        );
    }

    pub(super) fn callback(&self, cx: &mut Context<Self>) -> (Callback, mpsc::Receiver<String>) {
        let (sender, receiver) = mpsc::channel();
        let input = cx.new(|cx| {
            let mut field = SearchInput::new(cx);
            field.set_appearance(self.config.ui.clone(), self.theme.clone(), cx);
            field.set_label(&fl!("settings-models-callback"), cx);
            field.set_placeholder(&fl!("settings-models-callback"), cx);
            field.set_masked(true, cx);
            field
        });
        (Callback { input, sender }, receiver)
    }

    pub(super) fn callback_row(&self, callback: &Callback, cx: &mut Context<Self>) -> ui::Row {
        let field = callback.input.clone();
        let submit = ui::button(
            &self.theme,
            "models-callback-submit",
            fl!("settings-models-finish"),
            true,
        )
        .on_click(cx.listener(move |view, _, _, cx| view.submit_callback(&field, cx)));
        ui::row(
            &self.theme,
            "models-callback",
            fl!("settings-models-callback"),
        )
        .description(fl!("settings-models-callback-help"))
        .stacked()
        .control(div().w_full().min_w_0().child(callback.input.clone()))
        .control(submit)
    }

    fn submit_callback(&mut self, field: &Entity<SearchInput>, cx: &mut Context<Self>) {
        if !self.authorized(cx) {
            return self.disconnect_models(cx);
        }
        let Some(job) = &mut self.models.running else {
            return;
        };
        let (Some(challenge), Some(callback)) = (&job.login, &job.callback) else {
            return;
        };
        if &callback.input != field {
            return;
        }
        if Instant::now() >= challenge.expires {
            self.models.stop(cx);
            self.models.notice = Some(fl!("settings-models-bad-login"));
            cx.notify();
            return;
        }
        let input = field.read(cx).text().trim();
        if input.is_empty() || input.len() > 16384 || input.contains(['\r', '\n']) {
            job.message = fl!("settings-models-callback-invalid");
            cx.notify();
            return;
        }
        let value = input.to_owned();
        field.update(cx, SearchInput::clear_secret);
        if let Err(mut err) = callback.sender.send(value) {
            err.0.zeroize();
        }
        job.callback = None;
        job.login = None;
        job.message = fl!("settings-models-finishing");
        cx.notify();
    }
}
