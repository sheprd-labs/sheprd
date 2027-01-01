//! Routes refer only to the host's opaque, account-bound choices. The list
//! and confirmation belong to one snapshot revision, never to a running chat.
use super::{Editor, Operation, SettingsWindow, fl, ui};
use crate::settings_window::pages::models::{Pending, Snapshot, local};
use gpui::{prelude::*, *};
use sheprd_client::providers::{MAX_FALLBACKS, Model, Provider, Tuning};

const PAGE: usize = 6;

type Destination<'a> = (&'a Provider, &'a Model);

fn destination<'a>(saved: &'a Snapshot, choice: &str) -> Option<Destination<'a>> {
    saved.providers.iter().find_map(|provider| {
        let model = provider
            .models
            .iter()
            .find(|model| model.choice == choice)?;
        Some((provider, model))
    })
}

fn eligible(provider: &Provider, model: &Model) -> bool {
    provider.kind != local::KIND
        && provider.enabled
        && provider.ready
        && model.enabled
        && !model.choice.is_empty()
        && !provider.endpoint.is_empty()
        && matches!(model.status.as_str(), "untested" | "supported")
}

fn valid(saved: &Snapshot, revision: u64, primary: &str, tuning: &Tuning) -> bool {
    if saved.revision != revision || saved.profile != super::super::PROFILE {
        return false;
    }
    let Some((provider, model)) = destination(saved, primary) else {
        return false;
    };
    if (tuning.stream_transport.is_some() || !tuning.fallbacks.is_empty())
        && !saved.supports_routing
    {
        return false;
    }
    match tuning.stream_transport.as_deref() {
        None | Some("sse") => {}
        Some("websocket" | "auto")
            if provider.kind == "custom" && tuning.wire_api.as_deref() == Some("responses") => {}
        _ => return false,
    }
    if tuning.fallbacks.is_empty() {
        return true;
    }
    if !eligible(provider, model) || tuning.fallbacks.len() > MAX_FALLBACKS {
        return false;
    }
    tuning.fallbacks.iter().enumerate().all(|(index, choice)| {
        choice != primary
            && !tuning.fallbacks[..index].contains(choice)
            && destination(saved, choice).is_some_and(|(p, m)| eligible(p, m))
    })
}

#[derive(Default)]
pub(super) struct Picker {
    // Only used while selecting a destination. Rebuild when reopening so
    // the current model and already selected destinations are never offered.
    choices: Option<Vec<(usize, usize)>>,
    offset: usize,
}

impl Picker {
    fn open(saved: &Snapshot, editor: &Editor) -> Self {
        let mut choices = Vec::new();
        for (pi, provider) in saved.providers.iter().enumerate() {
            for (mi, model) in provider.models.iter().enumerate() {
                if !eligible(provider, model)
                    || model.choice == editor.choice
                    || editor.values.fallbacks.contains(&model.choice)
                {
                    continue;
                }
                choices.push((pi, mi));
            }
        }
        Self {
            choices: Some(choices),
            offset: 0,
        }
    }
}

impl SettingsWindow {
    pub(super) fn apply_tuning(&mut self, tuning: Tuning, cx: &mut Context<Self>) {
        let (Some(editor), Some(saved)) = (&self.models.tuning, &self.models.saved) else {
            return;
        };
        if !valid(saved, editor.revision, &editor.choice, &tuning) {
            self.models.notice = Some(fl!("settings-models-route-invalid"));
            self.body_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
            return;
        }
        let needs_consent = !tuning.fallbacks.is_empty();
        let operation = Operation::Tune {
            revision: editor.revision,
            choice: editor.choice.clone(),
            tuning,
        };
        if !needs_consent {
            return self.run_models(operation, cx);
        }
        self.models.pending = Some(Pending {
            question: fl!("settings-models-route-consent"),
            operation,
        });
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn destination_row(
        &self,
        id: String,
        label: String,
        destination: Option<Destination<'_>>,
    ) -> ui::Row {
        let Some((provider, model)) = destination else {
            return ui::row(&self.theme, id, label)
                .description(fl!("settings-models-route-invalid"))
                .stacked();
        };
        ui::row(
            &self.theme,
            id,
            format!("{label} · {} · {}", provider.alias, model.id),
        )
        .description(provider.endpoint.clone())
        .stacked()
    }

    pub(in crate::settings_window::pages::models) fn route_review(
        &self,
        pending: &Pending,
        cx: &mut Context<Self>,
    ) -> Div {
        let Operation::Tune {
            revision,
            choice,
            tuning,
        } = &pending.operation
        else {
            return div();
        };
        let Some(saved) = &self.models.saved else {
            return div();
        };
        let mut rows = vec![
            ui::row(
                &self.theme,
                "models-route-consent",
                fl!("settings-models-route-review"),
            )
            .description(pending.question.clone()),
            self.destination_row(
                "models-route-primary".into(),
                fl!("settings-models-route-primary"),
                destination(saved, choice),
            ),
        ];
        for (index, id) in tuning.fallbacks.iter().enumerate() {
            rows.push(self.destination_row(
                format!("models-route-review-{index}"),
                (index + 1).to_string(),
                destination(saved, id),
            ));
        }
        let ok = valid(saved, *revision, choice, tuning);
        let cancel = ui::button(
            &self.theme,
            "models-reject",
            fl!("chat-sign-in-cancel"),
            true,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            view.models.pending = None;
            cx.notify()
        }));
        let confirm = ui::button(
            &self.theme,
            "models-approve-routes",
            fl!("settings-models-route-allow"),
            ok,
        )
        .when(ok, |button| {
            button.on_click(cx.listener(|view, _, _, cx| {
                let Some(Pending { operation: op, .. }) = view.models.pending.take() else {
                    return;
                };
                let Operation::Tune {
                    revision,
                    choice,
                    tuning,
                } = &op
                else {
                    return;
                };
                if !view
                    .models
                    .saved
                    .as_ref()
                    .is_some_and(|saved| valid(saved, *revision, choice, tuning))
                {
                    view.models.notice = Some(fl!("settings-models-route-invalid"));
                    cx.notify();
                    return;
                }
                view.run_models(op, cx);
            }))
        });
        rows.push(
            ui::row(
                &self.theme,
                "models-route-final",
                if ok {
                    fl!("settings-models-route-new")
                } else {
                    fl!("settings-models-route-invalid")
                },
            )
            .stacked()
            .control(cancel)
            .control(confirm),
        );
        ui::rows_card(&self.theme, rows)
    }

    pub(super) fn fallback_rows(
        &self,
        editor: &Editor,
        saved: &Snapshot,
        cx: &mut Context<Self>,
    ) -> Vec<ui::Row> {
        let theme = &self.theme;
        let ids = &editor.values.fallbacks;
        let mut header = ui::row(
            theme,
            "models-fallbacks",
            fl!("settings-models-route-title"),
        )
        .description(fl!("settings-models-route-help"))
        .stacked();
        let primary_ready = destination(saved, &editor.choice).is_some_and(|(p, m)| eligible(p, m));
        if !primary_ready && ids.is_empty() {
            return vec![header.disabled(fl!("settings-models-route-invalid"))];
        }
        if let Some(choices) = &editor.picker.choices {
            let close = ui::button(
                theme,
                "models-route-close",
                fl!("chat-sign-in-cancel"),
                true,
            )
            .on_click(cx.listener(|view, _, _, cx| {
                if let Some(editor) = &mut view.models.tuning {
                    editor.picker = Picker::default();
                    cx.notify();
                }
            }));
            let mut rows = vec![header.control(close)];
            let start = editor.picker.offset;
            let end = (start + PAGE).min(choices.len());
            if choices.is_empty() {
                rows.push(ui::row(
                    theme,
                    "models-route-empty",
                    fl!("settings-models-route-empty"),
                ));
            }
            for (index, &(pi, mi)) in choices.iter().enumerate().take(end).skip(start) {
                let Some(p) = saved.providers.get(pi) else {
                    continue;
                };
                let Some(m) = p.models.get(mi) else { continue };
                let choice = m.choice.clone();
                let button = ui::button(
                    theme,
                    format!("models-route-choose-{index}"),
                    fl!("settings-models-route-add"),
                    true,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    let Some(editor) = &mut view.models.tuning else {
                        return;
                    };
                    let ids = &mut editor.values.fallbacks;
                    if ids.len() >= MAX_FALLBACKS
                        || ids.contains(&choice)
                        || choice == editor.choice
                    {
                        return;
                    }
                    ids.push(choice.clone());
                    editor.picker = Picker::default();
                    cx.notify();
                }));
                rows.push(
                    self.destination_row(
                        format!("models-route-candidate-{index}"),
                        (index + 1).to_string(),
                        Some((p, m)),
                    )
                    .control(button),
                );
            }
            if choices.len() > PAGE {
                let mut row = ui::row(
                    theme,
                    "models-route-pages",
                    format!("{}–{} / {}", start + 1, end, choices.len()),
                );
                for (id, label, offset) in [
                    (
                        "models-route-prev",
                        fl!("settings-models-prev"),
                        start.checked_sub(PAGE),
                    ),
                    (
                        "models-route-next",
                        fl!("settings-models-next"),
                        (end < choices.len()).then_some(end),
                    ),
                ] {
                    if let Some(offset) = offset {
                        row = row.control(ui::button(theme, id, label, true).on_click(
                            cx.listener(move |view, _, _, cx| {
                                if let Some(editor) = &mut view.models.tuning {
                                    editor.picker.offset = offset;
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                }
                rows.push(row);
            }
            return rows;
        }
        if primary_ready && ids.len() < MAX_FALLBACKS {
            header = header.control(
                ui::button(
                    theme,
                    "models-route-add",
                    fl!("settings-models-route-add"),
                    true,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    let (Some(editor), Some(saved)) = (&mut view.models.tuning, &view.models.saved)
                    else {
                        return;
                    };
                    editor.picker = Picker::open(saved, editor);
                    cx.notify();
                })),
            );
        }
        let mut rows = vec![header];
        for (index, id) in ids.iter().enumerate() {
            let mut row = self.destination_row(
                format!("models-route-target-{index}"),
                (index + 1).to_string(),
                destination(saved, id),
            );
            for (action, label, next) in [
                ("up", fl!("settings-models-route-up"), index.checked_sub(1)),
                (
                    "down",
                    fl!("settings-models-route-down"),
                    (index + 1 < ids.len()).then_some(index + 1),
                ),
                ("remove", fl!("settings-models-remove"), Some(index)),
            ] {
                let Some(next) = next else { continue };
                let id = id.clone();
                row = row.control(
                    ui::button(theme, format!("models-route-{action}-{index}"), label, true)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let Some(editor) = &mut view.models.tuning else {
                                return;
                            };
                            let ids = &mut editor.values.fallbacks;
                            if ids.get(index) != Some(&id) || next >= ids.len() {
                                return;
                            }
                            if index == next {
                                ids.remove(index);
                            } else {
                                ids.swap(index, next);
                            }
                            cx.notify();
                        })),
                );
            }
            rows.push(row);
        }
        rows
    }
}
