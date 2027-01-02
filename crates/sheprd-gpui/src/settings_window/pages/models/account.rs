//! Reviews keep only source metadata or an opaque model choice. Only the
//! helper may open an account file, and only after this review is approved.
use super::{
    Operation, PROFILE, Pending, SettingsWindow, Snapshot, auxiliary, connect::Form, fl, ui,
};
use gpui::{prelude::*, *};
use sheprd_client::providers::ImportSource;

fn matches_source(form: &Form, source: &ImportSource) -> bool {
    form.id.is_none()
        && form.preset.available
        && form.preset.kind == source.kind
        && source.audience == form.preset.endpoint
        && source.audience.starts_with("https://")
}

fn import_alias(form: &Form, source: &ImportSource, cx: &App) -> Option<String> {
    let alias = form.alias.read(cx).text().trim();
    (matches_source(form, source)
        && form.endpoint.read(cx).text().trim() == source.audience
        && !alias.is_empty()
        && super::safe_identity(alias)
        && form.key.read(cx).text().is_empty()
        && form.models.read(cx).text().trim().is_empty())
    .then(|| alias.to_owned())
}

impl SettingsWindow {
    pub(super) fn import_options(&self, form: &Form, cx: &mut Context<Self>) -> Option<Div> {
        let saved = self.models.saved.as_ref()?;
        if self.host.is_some() || saved.profile != PROFILE {
            return None;
        }
        let mut rows = vec![];
        for (i, source) in saved
            .imports
            .iter()
            .enumerate()
            .filter(|(_, s)| matches_source(form, s))
        {
            rows.push(
                ui::row(
                    &self.theme,
                    format!("models-source-{i}"),
                    source.label.clone(),
                )
                .description(source.audience.clone())
                .control(
                    ui::button(
                        &self.theme,
                        format!("models-import-{i}"),
                        fl!("settings-models-import-review"),
                        true,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| view.review_import(i, cx))),
                ),
            );
        }
        (!rows.is_empty()).then(|| {
            div()
                .child(ui::section(
                    &self.theme,
                    &fl!("settings-models-import"),
                    None,
                ))
                .child(ui::rows_card(&self.theme, rows))
        })
    }

    pub(super) fn review_import(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.host.is_some() || self.models.running.is_some() {
            return;
        }
        let (Some(form), Some(saved)) = (&self.models.form, &self.models.saved) else {
            return;
        };
        let Some(option) = saved.imports.get(index) else {
            return;
        };
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        if let Some(alias) = import_alias(form, option, cx) {
            self.models.pending = Some(Pending {
                question: fl!("settings-models-import-consent"),
                operation: Operation::Import {
                    revision: saved.revision,
                    source: option.source.clone(),
                    kind: option.kind.clone(),
                    audience: option.audience.clone(),
                    alias,
                    consent: true,
                },
            });
            self.models.notice = None;
        } else {
            self.models.notice = Some(fl!("settings-models-import-reset"));
        }
        cx.notify();
    }

    pub(super) fn account_permitted(&self, operation: &Operation, cx: &App) -> bool {
        let saved = self.models.saved.as_ref().filter(|s| s.profile == PROFILE);
        match operation {
            Operation::Import {
                revision,
                source,
                kind,
                audience,
                alias,
                consent,
            } => {
                let (Some(saved), Some(form)) = (saved, &self.models.form) else {
                    return false;
                };
                *consent
                    && self.host.is_none()
                    && self.models.grant.is_none()
                    && *revision == saved.revision
                    && saved.imports.iter().any(|s| {
                        s.source == *source
                            && s.kind == *kind
                            && s.audience == *audience
                            && import_alias(form, s, cx).as_ref() == Some(alias)
                    })
            }
            Operation::Auxiliary {
                revision,
                role,
                choice,
                consent,
            } => saved.is_some_and(|s| {
                *consent
                    && *revision == s.revision
                    && s.auxiliary.is_some()
                    && auxiliary::label(role).is_some()
                    && choice
                        .as_ref()
                        .is_none_or(|choice| auxiliary::destination(s, choice).is_some())
            }),
            _ => true,
        }
    }

    fn review_details(&self, op: &Operation, saved: &Snapshot) -> Option<Vec<ui::Row>> {
        let theme = &self.theme;
        match op {
            Operation::Import {
                source,
                kind,
                alias,
                audience,
                ..
            } => {
                let origin = saved
                    .imports
                    .iter()
                    .find(|s| s.source == *source && s.kind == *kind && s.audience == *audience)?;
                let form = self.models.form.as_ref()?;
                let name = if alias == &form.preset.name {
                    alias.clone()
                } else {
                    format!("{} · {alias}", form.preset.name)
                };
                let mut rows = vec![
                    ui::row(
                        theme,
                        "models-import-from",
                        fl!("settings-models-import-from"),
                    )
                    .description(origin.label.clone()),
                    ui::row(theme, "models-import-to", fl!("settings-models-import-to"))
                        .description(format!("{name} · {audience}")),
                ];
                if source == "codex-cli" {
                    rows.push(
                        ui::row(
                            theme,
                            "models-rotation",
                            fl!("settings-models-import-codex"),
                        )
                        .description(fl!("settings-models-import-rotation")),
                    );
                }
                Some(rows)
            }
            Operation::Auxiliary {
                role,
                choice: Some(choice),
                ..
            } => {
                let (provider, model) = auxiliary::destination(saved, choice)?;
                Some(vec![
                    ui::row(theme, "models-aux-destination", auxiliary::label(role)?).description(
                        format!("{} · {} · {}", provider.alias, model.id, provider.endpoint),
                    ),
                ])
            }
            _ => None,
        }
    }

    pub(super) fn account_review(&self, pending: &Pending, cx: &mut Context<Self>) -> Option<Div> {
        let approve = match pending.operation {
            Operation::Import { .. } => fl!("settings-models-import-approve"),
            Operation::Auxiliary { .. } => fl!("settings-models-aux-approve"),
            _ => return None,
        };
        let op = &pending.operation;
        let details = self
            .models
            .saved
            .as_ref()
            .and_then(|s| self.review_details(op, s));
        let valid = details.is_some() && self.permits_models(op, cx);
        let mut rows = details.unwrap_or_default();
        let question = if valid {
            pending.question.clone()
        } else {
            fl!("settings-models-review-expired")
        };
        let cancel = ui::button(
            &self.theme,
            "models-reject",
            fl!("chat-sign-in-cancel"),
            true,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            view.models.pending = None;
            cx.notify();
        }));
        let approve = ui::button(&self.theme, "models-approve", approve, valid).on_click(
            cx.listener(|view, _, _, cx| {
                let Some(pending) = view.models.pending.take() else {
                    return;
                };
                if !view.permits_models(&pending.operation, cx) {
                    view.models.notice = Some(fl!("settings-models-review-expired"));
                    cx.notify();
                    return;
                }
                view.run_models(pending.operation, cx);
            }),
        );
        rows.push(
            ui::row(
                &self.theme,
                "models-account-consent",
                fl!("settings-models-consent"),
            )
            .description(question)
            .stacked()
            .control(cancel)
            .control(approve),
        );
        Some(ui::rows_card(&self.theme, rows))
    }
}
