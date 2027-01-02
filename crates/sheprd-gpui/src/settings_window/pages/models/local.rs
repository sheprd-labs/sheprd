//! Local model lifecycle. Only Status runs when this page opens. A search or
//! download is a separate, reviewed request to the host's private helper.
use super::{Operation, Pending, SettingsWindow, Snapshot, fl, ui};
use crate::search_input::SearchInput;
use gpui::{prelude::*, *};
use sheprd_client::providers::{LocalAction, LocalModel, LocalState};
use std::collections::HashMap;

// keep-sorted start
mod library;
#[cfg(test)]
mod tests;
// keep-sorted end

pub(super) const KIND: &str = "local-llm";

pub(super) struct Panel {
    backend: String,
    query: Entity<SearchInput>,
    editing: Option<Edit>,
    choices: HashMap<String, String>,
}

enum Edit {
    File {
        repo: String,
        filename: Entity<SearchInput>,
    },
    Options {
        id: String,
        layers: Entity<SearchInput>,
        timeout: Entity<SearchInput>,
    },
}

pub(super) fn message(action: &LocalAction) -> String {
    match action {
        LocalAction::Status => fl!("settings-models-local-check"),
        LocalAction::Search { .. } => fl!("settings-models-local-searching"),
        LocalAction::Download { .. } => fl!("settings-models-local-downloading"),
        LocalAction::Load { .. } => fl!("settings-models-local-loading"),
        LocalAction::Unload { .. } => fl!("settings-models-local-unloading"),
        LocalAction::Settings { .. } | LocalAction::Remove { .. } => {
            fl!("settings-models-updating")
        }
    }
}

impl SettingsWindow {
    fn local_field(
        &self,
        label: String,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Entity<SearchInput> {
        cx.new(|cx| {
            let mut field = SearchInput::new(cx);
            field.set_appearance(self.config.ui.clone(), self.theme.clone(), cx);
            field.set_label(&label, cx);
            field.set_placeholder(&label, cx);
            field.set_text_quiet(value, cx);
            field
        })
    }

    pub(super) fn update_local(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) {
        let Some(state) = snapshot.local.as_ref().filter(|_| snapshot.supports_local) else {
            self.models.local = None;
            return;
        };
        let mut choices = HashMap::new();
        for model in snapshot
            .providers
            .iter()
            .filter(|p| p.kind == KIND && p.enabled && p.ready)
            .flat_map(|p| &p.models)
            .filter(|m| m.enabled)
        {
            choices
                .entry(model.id.clone())
                .or_insert_with(|| model.choice.clone());
        }
        if let Some(panel) = &mut self.models.local
            && state.backends.contains(&panel.backend)
        {
            panel.editing = None;
            panel.choices = choices;
            return;
        }
        self.models.local = Some(Panel {
            backend: state.backends.first().cloned().unwrap_or_default(),
            query: self.local_field(fl!("settings-models-local-query"), "", cx),
            editing: None,
            choices,
        });
    }

    pub(super) fn local_action(&mut self, action: LocalAction, cx: &mut Context<Self>) {
        let Some(saved) = self.models.saved.as_ref().filter(|s| s.supports_local) else {
            return;
        };
        let question = match &action {
            LocalAction::Search { backend, query, .. } => Some(fl!(
                "settings-models-local-search-confirm",
                query = query.as_str(),
                backend = backend.as_str()
            )),
            LocalAction::Download {
                backend,
                id,
                filename,
                ..
            } => {
                let source = filename
                    .as_ref()
                    .map_or_else(|| id.clone(), |name| format!("{id}/{name}"));
                Some(fl!(
                    "settings-models-local-download-confirm",
                    source = source,
                    backend = backend.as_str()
                ))
            }
            LocalAction::Remove { id, .. } => Some(fl!(
                "settings-models-local-remove-confirm",
                id = id.as_str()
            )),
            _ => None,
        };
        let operation = Operation::Local {
            revision: saved.revision,
            action,
        };
        let Some(question) = question else {
            return self.run_models(operation, cx);
        };
        self.models.pending = Some(Pending {
            question,
            operation,
        });
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn local_home(&self, saved: &Snapshot, cx: &mut Context<Self>) -> ui::Row {
        let count = saved.providers.iter().filter(|p| p.kind == KIND).count();
        ui::row(
            &self.theme,
            "local-models",
            fl!("settings-models-local-title"),
        )
        .description(fl!("settings-models-local-count", count = count))
        .control(
            ui::button(
                &self.theme,
                "local-open",
                fl!("settings-models-local-manage"),
                true,
            )
            .on_click(cx.listener(|view, _, _, cx| view.local_action(LocalAction::Status, cx))),
        )
    }

    pub(super) fn local_panel(
        &self,
        saved: &Snapshot,
        state: &LocalState,
        panel: &Panel,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = &self.theme;
        let back = ui::button(theme, "local-back", fl!("settings-models-local-back"), true)
            .on_click(cx.listener(|view, _, _, cx| {
                let Some(panel) = &mut view.models.local else {
                    return;
                };
                if panel.editing.take().is_none() {
                    view.models.local = None;
                }
                view.models.notice = None;
                view.body_scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }));
        let header = ui::row(theme, "local-hardware", fl!("settings-models-local-title"))
            .description(fl!(
                "settings-models-local-hardware",
                ram = state.total_ram_gb,
                backends = state.backends.join(" · ")
            ))
            .control(back)
            .control(
                ui::button(theme, "local-status", fl!("settings-models-reload"), true).on_click(
                    cx.listener(|view, _, _, cx| view.local_action(LocalAction::Status, cx)),
                ),
            );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(ui::rows_card(theme, vec![header]));
        if let Some(edit) = &panel.editing {
            return body.child(self.local_editor(edit, cx));
        }
        if !state.models.is_empty() {
            let installed = state
                .models
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    self.local_model(
                        i,
                        m,
                        panel.choices.get(&m.id).map(String::as_str),
                        saved,
                        cx,
                    )
                })
                .collect();
            body = body.child(ui::rows_card(theme, installed));
        }
        if state.backends.is_empty() {
            return body.child(self.control_note(fl!("settings-models-unavailable")));
        }
        body.child(self.local_library(state, panel, cx))
    }

    fn local_model(
        &self,
        index: usize,
        model: &LocalModel,
        choice: Option<&str>,
        saved: &Snapshot,
        cx: &mut Context<Self>,
    ) -> ui::Row {
        let theme = &self.theme;
        let button =
            |action: &str, label| ui::button(theme, format!("local-{action}-{index}"), label, true);
        let id = model.id.clone();
        let active = matches!(model.state.as_str(), "active" | "idle");
        let state = match model.state.as_str() {
            "active" => fl!("settings-models-local-active"),
            "missing" => fl!("settings-models-local-missing"),
            "idle" => fl!("settings-models-local-idle"),
            _ => fl!("settings-models-local-unloaded"),
        };
        let size = if active {
            fl!(
                "settings-models-local-memory",
                size = format!("{:.1}", model.bytes as f64 / 1_073_741_824.)
            )
        } else {
            String::new()
        };
        let mut row = ui::row(theme, format!("local-model-{index}"), model.name.clone())
            .description(format!("{} · {} · {state} {size}", model.backend, model.id))
            .stacked();
        if model.state != "missing"
            && let Some(choice) = choice
        {
            if saved.default_choice.as_deref() == Some(choice) {
                row = row.control(self.control_note(fl!("settings-models-default")));
            } else {
                let choice = choice.to_owned();
                let revision = saved.revision;
                row = row.control(button("select", fl!("settings-models-select")).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.run_models(
                            Operation::Select {
                                revision,
                                choice: choice.clone(),
                            },
                            cx,
                        );
                    }),
                ));
            }
        }
        let toggle = button(
            "toggle",
            if active {
                fl!("settings-models-local-unload")
            } else {
                fl!("settings-models-local-load")
            },
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.local_action(
                if active {
                    LocalAction::Unload { id: id.clone() }
                } else {
                    LocalAction::Load { id: id.clone() }
                },
                cx,
            );
        }));
        let id = model.id.clone();
        let gpu = model.gpu_layers.to_string();
        let idle = model
            .idle_timeout_secs
            .map(|n| n.to_string())
            .unwrap_or_default();
        let options = button("options", fl!("settings-models-tune")).on_click(cx.listener(
            move |view, _, _, cx| {
                view.local_edit(
                    Edit::Options {
                        id: id.clone(),
                        layers: view.local_field(fl!("settings-models-local-gpu"), &gpu, cx),
                        timeout: view.local_field(fl!("settings-models-local-timeout"), &idle, cx),
                    },
                    cx,
                );
            },
        ));
        let id = model.id.clone();
        let remove = button("remove", fl!("settings-models-remove")).on_click(cx.listener(
            move |view, _, _, cx| {
                view.local_action(
                    LocalAction::Remove {
                        id: id.clone(),
                        consent: true,
                    },
                    cx,
                );
            },
        ));
        if model.state == "missing" {
            return row.control(remove);
        }
        row.control(toggle).control(options).control(remove)
    }

    fn local_edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.models.local else {
            return;
        };
        panel.editing = Some(edit);
        self.models.notice = None;
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn local_editor(&self, edit: &Edit, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let field = |input: &Entity<SearchInput>| div().w_full().min_w_0().child(input.clone());
        let mut rows = match edit {
            Edit::File { repo, filename } => vec![
                ui::row(theme, "local-repo", repo.clone())
                    .description(fl!("settings-models-local-file"))
                    .stacked()
                    .control(field(filename)),
            ],
            Edit::Options {
                id,
                layers,
                timeout,
            } => vec![
                ui::row(theme, "local-layers", id.clone())
                    .description(fl!("settings-models-local-gpu"))
                    .stacked()
                    .control(field(layers)),
                ui::row(theme, "local-timeout", fl!("settings-models-local-timeout"))
                    .description(fl!("settings-models-local-idle-help"))
                    .stacked()
                    .control(field(timeout)),
            ],
        };
        let file = matches!(edit, Edit::File { .. });
        rows.push(
            ui::row(
                theme,
                "local-options",
                if file {
                    fl!("settings-models-local-review")
                } else {
                    fl!("settings-models-local-options")
                },
            )
            .control(
                ui::button(
                    theme,
                    "local-submit",
                    if file {
                        fl!("settings-models-local-download")
                    } else {
                        fl!("settings-models-apply")
                    },
                    true,
                )
                .on_click(cx.listener(|view, _, _, cx| view.submit_local(cx))),
            ),
        );
        ui::rows_card(theme, rows)
    }

    fn submit_local(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &self.models.local else {
            return;
        };
        let action = match &panel.editing {
            Some(Edit::File { repo, filename }) => {
                let name = filename.read(cx).text().trim();
                if !name.ends_with(".gguf")
                    || name.contains(['/', '\\'])
                    || name.len() > 512
                    || !super::safe_identity(name)
                {
                    self.models.notice = Some(fl!("settings-models-local-file"));
                    cx.notify();
                    return;
                }
                LocalAction::Download {
                    backend: panel.backend.clone(),
                    id: repo.clone(),
                    filename: Some(name.into()),
                    consent: true,
                }
            }
            Some(Edit::Options {
                id,
                layers,
                timeout,
            }) => {
                let seconds = timeout.read(cx).text().trim();
                let layers = layers
                    .read(cx)
                    .text()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n <= 1024);
                let idle = seconds.parse::<u64>().ok().filter(|n| *n <= 31_536_000);
                let Some(gpu_layers) = layers.filter(|_| seconds.is_empty() || idle.is_some())
                else {
                    self.models.notice = Some(fl!("settings-models-local-invalid"));
                    cx.notify();
                    return;
                };
                LocalAction::Settings {
                    id: id.clone(),
                    gpu_layers,
                    idle_timeout_secs: idle,
                }
            }
            None => return,
        };
        self.local_action(action, cx);
    }
}
