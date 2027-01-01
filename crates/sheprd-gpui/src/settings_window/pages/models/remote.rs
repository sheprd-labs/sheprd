//! A grant belongs to the current Models page, never to a settings mirror,
//! the chat, or the application's general SSH connection.
use super::{Operation, PROFILE, Running, Section, SettingsWindow, fl, ui};
use crate::settings_window::Place;
use gpui::{prelude::*, *};
use sheprd_client::{RemoteHost, providers::ManageProviders};
use std::sync::{Arc, atomic::AtomicBool};

pub(super) struct Grant {
    pub(super) client: ManageProviders,
}

impl Drop for Grant {
    fn drop(&mut self) {
        self.client.revoke();
    }
}

impl SettingsWindow {
    fn models_ssh(&self) -> Option<String> {
        let Place::Host(host) = self.place() else {
            return None;
        };
        let RemoteHost::Ssh(target) = host.host else {
            return None;
        };
        Some(target)
    }

    fn connected_ssh(&self, cx: &App) -> Option<String> {
        let target = self.models_ssh()?;
        self.source.upgrade()?.read(cx).models_endpoint(&target)?;
        Some(target)
    }

    pub(super) fn authorized(&self, cx: &App) -> bool {
        match &self.models.grant {
            None => self.host.is_none(),
            Some(grant) => {
                grant.client.profile() == PROFILE
                    && self.connected_ssh(cx).as_deref() == Some(grant.client.target())
            }
        }
    }

    pub(super) fn permits_models(&self, op: &Operation, cx: &App) -> bool {
        if !self.authorized(cx) {
            return false;
        }
        if self.host.is_some() && matches!(op, Operation::Import { .. }) {
            return false;
        }
        if self.host.is_some()
            && matches!(op, Operation::Oauth { draft, .. } if draft.kind == "openai-codex")
        {
            return false;
        }
        self.account_permitted(op, cx)
    }

    pub(super) fn current_models_job(
        &mut self,
        token: &Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.models.current(token) {
            return false;
        }
        if !self.authorized(cx) {
            self.disconnect_models(cx);
            return false;
        }
        true
    }

    pub(in crate::settings_window) fn sync_models_host(&mut self, cx: &mut Context<Self>) {
        if self.models.grant.is_some() && !self.authorized(cx)
            || self.models.running.is_some() && self.connected_ssh(cx).is_none()
        {
            self.disconnect_models(cx);
        }
    }

    pub(super) fn disconnect_models(&mut self, cx: &mut Context<Self>) {
        self.close_models(cx);
        self.models.notice = Some(fl!("settings-models-host-lost"));
        cx.notify();
    }

    fn authorize_models(&mut self, target: String, cx: &mut Context<Self>) {
        if self.section != Section::Models
            || self.closing.is_some()
            || self.quitting
            || self.models.grant.is_some()
            || self.models.running.is_some()
            || self.connected_ssh(cx).as_ref() != Some(&target)
        {
            return;
        }
        let Some(owner) = self.source.upgrade() else {
            return;
        };
        self.models._remote_owner = Some(cx.observe_release(&owner, |view, _, cx| {
            view.disconnect_models(cx);
        }));
        let token = Arc::new(AtomicBool::new(false));
        self.models.running = Some(Running {
            cancel: token.clone(),
            message: fl!("settings-models-host-check"),
            login: None,
            callback: None,
            refresh_local: false,
        });
        self.models.notice = None;
        cx.notify();
        let verifying = cx.background_executor().spawn(async move {
            ManageProviders::authorize_ssh(&target, PROFILE).map(|client| Grant { client })
        });
        cx.spawn(async move |this, cx| {
            let result = verifying.await;
            let _ = this.update(cx, |view, cx| {
                if !view.models.current(&token) {
                    return;
                }
                view.models.stop(cx);
                let Ok(grant) = result else {
                    return view.disconnect_models(cx);
                };
                view.models.grant = Some(grant);
                if !view.authorized(cx) {
                    return view.disconnect_models(cx);
                }
                view.run_models(Operation::Snapshot, cx);
            });
        })
        .detach();
    }

    pub(super) fn host_approval(&self, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let Some(target) = self.models_ssh() else {
            return ui::rows_card(
                theme,
                vec![ui::row(theme, "models-host", fl!("settings-models-remote"))],
            );
        };
        let online = self.connected_ssh(cx).is_some();
        let mut rows = vec![
            ui::row(
                theme,
                "models-host",
                fl!("settings-models-host-name", target = target.as_str()),
            )
            .description(fl!("settings-models-host-approval"))
            .stacked()
            .control(
                ui::button(
                    theme,
                    "models-authorize",
                    fl!("settings-models-host-allow"),
                    online,
                )
                .on_click(
                    cx.listener(move |view, _, _, cx| view.authorize_models(target.clone(), cx)),
                ),
            ),
        ];
        if !online {
            rows.push(ui::row(
                theme,
                "models-offline",
                fl!("settings-models-host-offline"),
            ));
        } else if let Some(notice) = &self.models.notice {
            rows.push(ui::row(theme, "models-status", notice.clone()));
        }
        ui::rows_card(theme, rows)
    }

    pub(super) fn model_host_header(&self, cx: &mut Context<Self>) -> ui::Row {
        let Some(target) = self.models_ssh() else {
            return ui::row(&self.theme, "models-host", fl!("settings-models-host"))
                .description(fl!("settings-models-profile-note"));
        };
        let mut row = ui::row(
            &self.theme,
            "models-host",
            fl!("settings-models-host-name", target = target.as_str()),
        )
        .description(fl!("settings-models-host-scope"));
        if self.models.grant.is_some() {
            row = row.control(
                ui::button(
                    &self.theme,
                    "models-disconnect",
                    fl!("settings-models-host-end"),
                    true,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.close_models(cx);
                    cx.notify();
                })),
            );
        }
        row
    }
}
