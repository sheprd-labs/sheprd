//! Render a bounded slice of a single expanded catalog. The opaque choice,
//! never the visible model ID, is used for selection and preferences.
use super::{Operation, Pending, SettingsWindow, Snapshot, fl, local, safe_text, ui};
use gpui::{prelude::*, *};
use sheprd_client::providers::{Model, ModelStatus, Provider, ReasoningEffort};
use std::{collections::HashMap, time::Instant};

const PAGE: usize = 10;

fn buttons() -> Div {
    div().flex().flex_wrap().gap(px(6.)).items_center()
}

fn model_state(model: &Model) -> String {
    let mut state = match model.status {
        ModelStatus::Supported => fl!("settings-models-supported"),
        ModelStatus::Untested => fl!("settings-models-untested"),
        ModelStatus::Unsupported => fl!("settings-models-unsupported"),
        ModelStatus::Unavailable => fl!("settings-models-unavailable"),
        ModelStatus::Limited => fl!("settings-models-limited"),
    };
    if let Some(reason) = &model.reason {
        state = format!("{state} · {}", safe_text(reason, 140));
    }
    if model.enabled {
        state
    } else {
        format!("{} · {state}", fl!("settings-models-disabled"))
    }
}

fn usable(p: &Provider, m: &Model) -> bool {
    p.enabled && p.ready && m.enabled && m.status != ModelStatus::Unsupported
}

pub(super) fn default_model(snapshot: &Snapshot) -> Option<(&Provider, &Model)> {
    let choice = snapshot.default_choice.as_ref()?;
    snapshot.providers.iter().find_map(|p| {
        p.models
            .iter()
            .find(|m| m.choice == *choice && usable(p, m))
            .map(|m| (p, m))
    })
}

impl SettingsWindow {
    pub(in crate::settings_window) fn render_models(&self, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let page = div().flex().flex_col().gap(px(10.));
        let models = &self.models;
        if self.host.is_some() && models.grant.is_none() && models.running.is_none() {
            return page.child(self.host_approval(cx));
        }
        let mut header = self.model_host_header(cx);
        if let Some(job) = &models.running {
            let cancel = ui::button(theme, "models-cancel", fl!("chat-sign-in-cancel"), true)
                .on_click(cx.listener(|view, _, _, cx| {
                    let refresh = view
                        .models
                        .running
                        .as_ref()
                        .is_some_and(|job| job.refresh_local);
                    view.models.stop(cx);
                    if refresh {
                        return view
                            .local_action(sheprd_client::providers::LocalAction::Status, cx);
                    }
                    view.models.notice = Some(fl!("settings-models-cancelled"));
                    cx.notify();
                }));
            let mut rows = vec![
                header,
                ui::row(theme, "models-progress", job.message.clone()).control(cancel),
            ];
            if let Some(login) = &job.login {
                let left = login
                    .expires
                    .saturating_duration_since(Instant::now())
                    .as_secs();
                let mut challenge = ui::row(
                    theme,
                    "models-login",
                    fl!("settings-models-expiry", seconds = left),
                );
                if let Some(code) = &login.code {
                    challenge =
                        challenge.description(fl!("settings-models-device", code = code.as_str()));
                }
                let open = ui::button(
                    theme,
                    "models-login-open",
                    fl!("chat-sign-in-open"),
                    left > 0,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    let Some(login) = view
                        .models
                        .running
                        .as_ref()
                        .and_then(|job| job.login.as_ref())
                    else {
                        return;
                    };
                    if Instant::now() < login.expires {
                        cx.open_url(&login.url)
                    }
                }));
                rows.push(challenge.control(open));
                if let Some(callback) = &job.callback {
                    rows.push(self.callback_row(callback, cx));
                }
            }
            return page.child(ui::rows_card(theme, rows));
        }
        if let Some(confirm) = &models.pending {
            if let Some(review) = self.account_review(confirm, cx) {
                return page.child(ui::rows_card(theme, vec![header])).child(review);
            }
            if matches!(confirm.operation, Operation::Tune { .. }) {
                return page
                    .child(ui::rows_card(theme, vec![header]))
                    .child(self.route_review(confirm, cx));
            }
            let confirm = ui::row(theme, "models-confirm", fl!("settings-models-consent"))
                .description(confirm.question.clone())
                .stacked()
                .control(
                    ui::button(theme, "models-reject", fl!("chat-sign-in-cancel"), true).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.models.pending = None;
                            cx.notify()
                        }),
                    ),
                )
                .control(
                    ui::button(
                        theme,
                        "models-approve",
                        fl!("settings-models-confirm"),
                        true,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(pending) = view.models.pending.take() {
                            view.run_models(pending.operation, cx);
                        }
                    })),
                );
            return page.child(ui::rows_card(theme, vec![header, confirm]));
        }
        if models.form.is_none()
            && models.tuning.is_none()
            && models.local.is_none()
            && models.auxiliary.is_none()
        {
            header = header.control(
                ui::button(theme, "models-reload", fl!("settings-models-reload"), true).on_click(
                    cx.listener(|view, _, _, cx| view.run_models(Operation::Snapshot, cx)),
                ),
            );
        }
        let mut rows = vec![header];
        if let Some(warning) = &models.warning {
            rows.push(ui::row(theme, "models-warning", warning.clone()));
        }
        if let Some(message) = &models.notice {
            rows.push(ui::row(theme, "models-status", message.clone()));
        }
        let Some(saved) = &models.saved else {
            return page.child(ui::rows_card(theme, rows));
        };
        if saved.supports_local
            && let (Some(state), Some(panel)) = (&saved.local, &models.local)
        {
            return page
                .child(ui::rows_card(theme, rows))
                .child(self.local_panel(saved, state, panel, cx));
        }
        if let Some(editor) = &models.auxiliary {
            return page
                .child(ui::rows_card(theme, rows))
                .child(self.auxiliary_panel(saved, editor, cx));
        }
        if let Some(editor) = &models.tuning {
            return page
                .child(ui::rows_card(theme, rows))
                .child(self.tuning_form(editor, cx));
        }
        if let Some(form) = &models.form {
            return page
                .child(ui::rows_card(theme, rows))
                .child(self.provider_form(form, cx));
        }
        if let Some((provider, model)) = default_model(saved) {
            let mut row =
                ui::row(theme, "models-default", fl!("settings-models-default")).description(
                    format!("{} · {} · {}", provider.alias, model.id, provider.endpoint),
                );
            if models.returning {
                row = row.control(
                    ui::button(theme, "models-return", fl!("settings-models-return"), true)
                        .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                );
            }
            rows.push(row);
        }
        if saved.auxiliary.is_some() && !saved.providers.is_empty() {
            rows.push(self.auxiliary_home(cx));
        }
        if saved.supports_local {
            rows.push(self.local_home(saved, cx));
        }
        let mut page = page.child(ui::rows_card(theme, rows));
        if models.adding {
            let mut catalog = Vec::new();
            for (index, preset) in saved.catalog.iter().enumerate() {
                if preset.kind == local::KIND {
                    continue;
                }
                let mut row = ui::row(theme, format!("models-preset-{index}"), preset.name.clone());
                if !preset.available {
                    catalog.push(row.disabled(fl!("settings-models-unavailable")));
                    continue;
                }
                if !preset.endpoint.is_empty() {
                    row = row.description(preset.endpoint.clone());
                }
                let revision = saved.revision;
                catalog.push(
                    row.control(
                        ui::button(
                            theme,
                            format!("models-connect-{index}"),
                            fl!("settings-models-connect"),
                            true,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(preset) = view
                                .models
                                .saved
                                .as_ref()
                                .filter(|s| s.revision == revision)
                                .and_then(|s| s.catalog.get(index))
                            {
                                view.edit_model_provider(preset.clone(), None, cx);
                            }
                        })),
                    ),
                );
            }
            if !saved.providers.is_empty() {
                page = page.child(
                    ui::button(theme, "models-back", fl!("chat-sign-in-cancel"), true).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.models.adding = false;
                            cx.notify()
                        }),
                    ),
                );
            }
            return page
                .child(ui::section(theme, &fl!("settings-models-add"), None))
                .child(ui::rows_card(theme, catalog));
        }
        page = page.child(buttons().child(
            ui::button(theme, "models-add", fl!("settings-models-add"), true).on_click(
                cx.listener(|view, _, _, cx| {
                    view.models.adding = true;
                    view.models.notice = None;
                    cx.notify();
                }),
            ),
        ));
        let mut presets = HashMap::new();
        for (index, preset) in saved
            .catalog
            .iter()
            .enumerate()
            .filter(|(_, p)| p.available)
        {
            presets.entry(preset.kind.as_str()).or_insert(index);
        }
        let accounts = saved
            .providers
            .iter()
            .enumerate()
            .filter(|(_, p)| p.kind != local::KIND);
        let count = accounts.clone().count();
        let start = models
            .provider_offset
            .min(count.saturating_sub(1) / PAGE * PAGE);
        for (index, provider) in accounts.skip(start).take(PAGE) {
            let preset = presets.get(provider.kind.as_str()).copied();
            page = page.child(self.provider_card(index, provider, preset, saved, cx));
        }
        if count > PAGE {
            let mut controls = buttons();
            for (id, label, next) in [
                (
                    "models-accounts-prev",
                    fl!("settings-models-prev"),
                    start.checked_sub(PAGE),
                ),
                (
                    "models-accounts-next",
                    fl!("settings-models-next"),
                    (start + PAGE < count).then_some(start + PAGE),
                ),
            ] {
                if let Some(offset) = next {
                    controls = controls.child(ui::button(theme, id, label, true).on_click(
                        cx.listener(move |view, _, _, cx| {
                            view.models.provider_offset = offset;
                            view.body_scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        }),
                    ));
                }
            }
            page = page.child(controls);
        }
        page
    }

    /// Confirmations contain only safe operations, never an input draft.
    fn model_action(
        &self,
        id: String,
        label: String,
        op: Operation,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::button(&self.theme, id, label, true).on_click(cx.listener(move |view, _, _, cx| {
            let question = match &op {
                Operation::Detect {
                    model: Some(model), ..
                } => Some(fl!("settings-models-charge-one", model = model.as_str())),
                Operation::Detect { .. } => Some(fl!("settings-models-charge")),
                Operation::SignOut { .. } => Some(fl!("settings-models-sign-out-confirm")),
                Operation::Remove { .. } => Some(fl!("settings-models-remove-confirm")),
                _ => None,
            };
            let Some(question) = question else {
                return view.run_models(op.clone(), cx);
            };
            view.models.pending = Some(Pending {
                question,
                operation: op.clone(),
            });
            view.body_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }))
    }

    fn provider_card(
        &self,
        index: usize,
        p: &Provider,
        preset: Option<usize>,
        saved: &Snapshot,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = &self.theme;
        let revision = saved.revision;
        let remove = self.model_action(
            format!("models-remove-{index}"),
            fl!("settings-models-remove"),
            Operation::Remove {
                revision,
                id: p.id.clone(),
            },
            cx,
        );
        if self.models.blocked.contains(&p.id) {
            let row = ui::row(
                theme,
                format!("models-account-{index}"),
                format!("{} · {}", p.alias, p.endpoint),
            )
            .description(fl!("settings-models-unsafe-account"))
            .stacked()
            .control(remove);
            return ui::rows_card(theme, vec![row]);
        }
        let expanded = self.models.expanded.as_ref() == Some(&p.id);
        let status = if !p.enabled {
            fl!("settings-models-disabled")
        } else if p.ready {
            fl!("settings-models-ready")
        } else {
            fl!("settings-models-sign-in-needed")
        };
        let id = p.id.clone();
        let expand = ui::button(
            theme,
            format!("models-expand-{index}"),
            fl!("settings-models-list", count = p.models.len()),
            true,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.models.expanded = (!expanded).then(|| id.clone());
            view.models.offset = 0;
            cx.notify();
        }));
        let mut actions = buttons().child(expand);
        if let Some(preset) = preset {
            actions = actions.child(
                ui::button(
                    theme,
                    format!("models-edit-{index}"),
                    fl!("settings-models-edit"),
                    true,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    let Some(saved) = view
                        .models
                        .saved
                        .as_ref()
                        .filter(|s| s.revision == revision)
                    else {
                        return;
                    };
                    let (Some(provider), Some(preset)) =
                        (saved.providers.get(index), saved.catalog.get(preset))
                    else {
                        return;
                    };
                    if provider.kind != preset.kind || view.models.blocked.contains(&provider.id) {
                        return;
                    }
                    let provider = provider.clone();
                    view.edit_model_provider(preset.clone(), Some(&provider), cx);
                })),
            );
        }
        let action = |name: &str, label, op, cx: &mut Context<Self>| {
            self.model_action(format!("models-{name}-{index}"), label, op, cx)
        };
        if p.enabled && p.ready {
            actions = actions
                .child(action(
                    "refresh",
                    fl!("settings-models-refresh"),
                    Operation::Refresh {
                        revision,
                        id: p.id.clone(),
                    },
                    cx,
                ))
                .child(action(
                    "detect",
                    fl!("settings-models-detect"),
                    Operation::Detect {
                        revision,
                        id: p.id.clone(),
                        billable: true,
                        model: None,
                    },
                    cx,
                ));
        }
        actions = actions.child(action(
            "enabled",
            toggle_label(p.enabled),
            Operation::Enable {
                revision,
                id: p.id.clone(),
                enabled: !p.enabled,
            },
            cx,
        ));
        if p.has_key {
            actions = actions.child(action(
                "logout",
                fl!("settings-models-sign-out"),
                Operation::SignOut {
                    revision,
                    id: p.id.clone(),
                },
                cx,
            ));
        }
        actions = actions.child(remove);
        let row = ui::row(theme, format!("models-account-{index}"), p.alias.clone())
            .description(format!("{status} · {}", p.endpoint))
            .stacked()
            .control(actions);
        let mut rows = vec![row];
        if expanded {
            let start = self
                .models
                .offset
                .min(p.models.len().saturating_sub(1) / PAGE * PAGE);
            let end = (start + PAGE).min(p.models.len());
            for (i, model) in p.models[start..end].iter().enumerate() {
                rows.push(self.model_row(i, p, model, saved, cx));
            }
            if p.models.len() > PAGE {
                let mut row = ui::row(
                    theme,
                    "models-pagination",
                    format!("{}–{} / {}", start + 1, end, p.models.len()),
                );
                for (id, label, next) in [
                    (
                        "models-prev",
                        fl!("settings-models-prev"),
                        start.checked_sub(PAGE),
                    ),
                    (
                        "models-next",
                        fl!("settings-models-next"),
                        (end < p.models.len()).then_some(end),
                    ),
                ] {
                    if let Some(offset) = next {
                        row = row.control(ui::button(theme, id, label, true).on_click(
                            cx.listener(move |view, _, _, cx| {
                                view.models.offset = offset;
                                cx.notify();
                            }),
                        ));
                    }
                }
                rows.push(row);
            }
        }
        ui::rows_card(theme, rows)
    }

    fn model_row(
        &self,
        i: usize,
        provider: &Provider,
        m: &Model,
        saved: &Snapshot,
        cx: &mut Context<Self>,
    ) -> ui::Row {
        let revision = saved.revision;
        let choice = &m.choice;
        let prefs = |enabled, favorite, reasoning| Operation::Model {
            revision,
            choice: choice.clone(),
            enabled,
            favorite,
            reasoning,
        };
        let action = |name: &str, label, op, cx: &mut Context<Self>| {
            self.model_action(format!("models-choice-{name}-{i}"), label, op, cx)
        };
        let mut actions = buttons();
        let mut status = model_state(m);
        if !m.tuning.fallbacks.is_empty() {
            status = format!(
                "{status} · {}",
                fl!(
                    "settings-models-route-count",
                    count = m.tuning.fallbacks.len()
                )
            );
        }
        if saved.default_choice.as_ref() == Some(choice) {
            status = format!("{} · {status}", fl!("settings-models-default"));
        } else if usable(provider, m) {
            actions = actions.child(action(
                "select",
                fl!("settings-models-select"),
                Operation::Select {
                    revision,
                    choice: choice.clone(),
                },
                cx,
            ));
        }
        if provider.enabled && provider.ready && m.enabled {
            actions = actions.child(action(
                "test",
                fl!("settings-models-test-one"),
                Operation::Detect {
                    revision,
                    id: provider.id.clone(),
                    billable: true,
                    model: Some(m.id.clone()),
                },
                cx,
            ));
        }
        actions = actions
            .child(action(
                "favorite",
                if m.favorite {
                    fl!("settings-models-unfavorite")
                } else {
                    fl!("settings-models-favorite")
                },
                prefs(m.enabled, !m.favorite, m.reasoning),
                cx,
            ))
            .child(action(
                "enabled",
                toggle_label(m.enabled),
                prefs(!m.enabled, m.favorite, m.reasoning),
                cx,
            ));
        actions = actions.child(self.tuning_button(i, &provider.kind, m, revision, cx));
        let mut row = ui::row(&self.theme, format!("models-choice-{i}"), m.id.clone())
            .description(status)
            .stacked()
            .control(actions);
        if saved.default_choice.as_ref() == Some(choice) {
            let mut levels = buttons().child(self.control_note(fl!("settings-models-effort")));
            for next in std::iter::once(None).chain(ReasoningEffort::ALL.iter().copied().map(Some))
            {
                let (level, label) = match next {
                    None => ("", fl!("settings-models-auto")),
                    Some(effort) => (effort.as_str(), effort.as_str().to_owned()),
                };
                if next == m.reasoning {
                    levels = levels.child(div().font_weight(FontWeight::SEMIBOLD).child(label));
                } else {
                    levels = levels.child(action(
                        &format!("reason-{level}"),
                        label,
                        prefs(m.enabled, m.favorite, next),
                        cx,
                    ));
                }
            }
            row = row.control(levels);
        }
        row
    }
}

fn toggle_label(enabled: bool) -> String {
    if enabled {
        fl!("settings-models-disable")
    } else {
        fl!("settings-models-enable")
    }
}
