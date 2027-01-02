use super::{Edit, LocalAction, LocalState, Panel, SettingsWindow, fl, ui};
use gpui::{prelude::*, *};

impl SettingsWindow {
    pub(super) fn local_library(
        &self,
        state: &LocalState,
        panel: &Panel,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = &self.theme;
        let mut rows = Vec::new();
        if state.backends.len() > 1 {
            let mut backend = ui::row(theme, "local-backend", fl!("settings-models-local-backend"));
            for (i, name) in state.backends.iter().enumerate() {
                let target = name.clone();
                backend = backend.control(
                    ui::button(
                        theme,
                        format!("local-backend-{i}"),
                        name.clone(),
                        name != &panel.backend,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let Some(panel) = &mut view.models.local else {
                            return;
                        };
                        if panel.backend == target {
                            return;
                        }
                        panel.backend = target.clone();
                        if let Some(state) =
                            view.models.saved.as_mut().and_then(|s| s.local.as_mut())
                        {
                            state.results.clear();
                        }
                        cx.notify();
                    })),
                );
            }
            rows.push(backend);
        }
        rows.push(
            ui::row(
                theme,
                "local-search-field",
                fl!(
                    "settings-models-local-find",
                    backend = panel.backend.as_str()
                ),
            )
            .description(fl!("settings-models-local-search-info"))
            .stacked()
            .control(div().w_full().min_w_0().child(panel.query.clone()))
            .control(
                ui::button(
                    theme,
                    "local-search",
                    fl!("settings-models-local-search"),
                    true,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    let Some(panel) = &view.models.local else {
                        return;
                    };
                    let query = panel.query.read(cx).text().trim();
                    if query.is_empty() || query.len() > 256 || query.chars().any(char::is_control)
                    {
                        view.models.notice = Some(fl!("settings-models-local-query"));
                        cx.notify();
                        return;
                    }
                    view.local_action(
                        LocalAction::Search {
                            backend: panel.backend.clone(),
                            query: query.into(),
                            consent: true,
                        },
                        cx,
                    );
                })),
            ),
        );
        for (index, result) in state.results.iter().enumerate() {
            let repo = result.id.clone();
            let backend = panel.backend.clone();
            let button = ui::button(
                theme,
                format!("local-result-{index}"),
                fl!("settings-models-local-review"),
                true,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if backend == "GGUF" {
                    let filename = view.local_field(fl!("settings-models-local-file"), "", cx);
                    return view.local_edit(
                        Edit::File {
                            repo: repo.clone(),
                            filename,
                        },
                        cx,
                    );
                }
                view.local_action(
                    LocalAction::Download {
                        backend: backend.clone(),
                        id: repo.clone(),
                        filename: None,
                        consent: true,
                    },
                    cx,
                );
            }));
            rows.push(
                ui::row(theme, format!("local-hit-{index}"), result.id.clone())
                    .description(fl!(
                        "settings-models-local-metrics",
                        downloads = result.downloads,
                        likes = result.likes
                    ))
                    .control(button),
            );
        }
        let mut body = div().child(ui::rows_card(theme, rows));
        let mut suggestions = Vec::new();
        for (index, item) in state.suggestions.iter().enumerate() {
            if item.backend != panel.backend || state.models.iter().any(|m| m.id == item.id) {
                continue;
            }
            let id = item.id.clone();
            let backend = item.backend.clone();
            let button = ui::button(
                theme,
                format!("local-download-{index}"),
                fl!("settings-models-local-download"),
                true,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.local_action(
                    LocalAction::Download {
                        backend: backend.clone(),
                        id: id.clone(),
                        filename: None,
                        consent: true,
                    },
                    cx,
                );
            }));
            suggestions.push(
                ui::row(
                    theme,
                    format!("local-suggestion-{index}"),
                    item.name.clone(),
                )
                .description(format!("{} · {}", item.backend, item.id))
                .control(button),
            );
        }
        if !suggestions.is_empty() {
            body = body
                .child(ui::section(
                    theme,
                    &fl!("settings-models-local-suggested"),
                    None,
                ))
                .child(ui::rows_card(theme, suggestions));
        }
        body
    }
}
