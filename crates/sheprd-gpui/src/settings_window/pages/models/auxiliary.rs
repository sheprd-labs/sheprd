//! Per-profile preferences. Resolve the exact opaque choice for review and
//! let the helper check the same revision again when saving.
use super::{Operation, Pending, SettingsWindow, Snapshot, fl, local, ui};
use gpui::{prelude::*, *};
use sheprd_client::providers::{Auxiliary, Model, Provider};

const PAGE: usize = 8;

#[derive(Default)]
pub(super) struct Editor {
    role: Option<&'static str>,
    choices: Vec<(usize, usize)>,
    offset: usize,
}

fn preferences(prefs: &Auxiliary) -> [(&'static str, &Option<String>); 3] {
    [
        ("compaction", &prefs.compaction),
        ("vision", &prefs.vision),
        ("titles", &prefs.titles),
    ]
}

pub(super) fn label(role: &str) -> Option<String> {
    match role {
        "compaction" => Some(fl!("settings-models-aux-compaction")),
        "vision" => Some(fl!("settings-models-aux-vision")),
        "titles" => Some(fl!("settings-models-aux-titles")),
        _ => None,
    }
}

fn eligible(saved: &Snapshot, p: &Provider, model: &Model) -> bool {
    p.enabled
        && p.ready
        && model.enabled
        && !model.choice.is_empty()
        && !p.endpoint.is_empty()
        && (p.kind != local::KIND || saved.supports_local)
        && matches!(model.status.as_str(), "untested" | "supported")
}

pub(super) fn destination<'a>(
    saved: &'a Snapshot,
    choice: &str,
) -> Option<(&'a Provider, &'a Model)> {
    let mut matches = saved.providers.iter().flat_map(|p| {
        p.models
            .iter()
            .filter(|m| m.choice == choice)
            .map(move |m| (p, m))
    });
    let (provider, model) = matches.next()?;
    (matches.next().is_none() && eligible(saved, provider, model)).then_some((provider, model))
}

impl SettingsWindow {
    pub(super) fn auxiliary_home(&self, cx: &mut Context<Self>) -> ui::Row {
        let button = ui::button(
            &self.theme,
            "models-aux-open",
            fl!("settings-models-edit"),
            true,
        )
        .on_click(cx.listener(|view, _, _, cx| view.show_auxiliary(None, cx)));
        ui::row(&self.theme, "models-aux", fl!("settings-models-aux"))
            .description(fl!("settings-models-aux-note"))
            .control(button)
    }

    pub(super) fn show_auxiliary(&mut self, role: Option<&'static str>, cx: &mut Context<Self>) {
        let Some(saved) = self.models.saved.as_ref().filter(|s| s.auxiliary.is_some()) else {
            return;
        };
        let mut editor = Editor {
            role,
            ..Default::default()
        };
        if role.is_some() {
            for (pi, provider) in saved.providers.iter().enumerate() {
                for (mi, model) in provider.models.iter().enumerate() {
                    if eligible(saved, provider, model) {
                        editor.choices.push((pi, mi));
                    }
                }
            }
        }
        self.models.auxiliary = Some(editor);
        self.models.notice = None;
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn review_auxiliary(
        &mut self,
        role: &str,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(saved) = self.models.saved.as_ref() else {
            return;
        };
        let clear = choice.is_none();
        let operation = Operation::Auxiliary {
            revision: saved.revision,
            role: role.to_owned(),
            choice,
            consent: true,
        };
        if !self.permits_models(&operation, cx) {
            return;
        }
        if clear {
            return self.run_models(operation, cx);
        }
        let question = match role {
            "compaction" => fl!("settings-models-aux-consent-compaction"),
            "vision" => fl!("settings-models-aux-consent-vision"),
            "titles" => fl!("settings-models-aux-consent-titles"),
            _ => return,
        };
        self.models.pending = Some(Pending {
            question,
            operation,
        });
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn auxiliary_panel(
        &self,
        saved: &Snapshot,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(prefs) = &saved.auxiliary else {
            return div();
        };
        let theme = &self.theme;
        let picking = editor.role.is_some();
        let back = ui::button(theme, "models-aux-back", fl!("chat-sign-in-cancel"), true).on_click(
            cx.listener(move |view, _, _, cx| {
                if picking {
                    return view.show_auxiliary(None, cx);
                }
                view.models.auxiliary = None;
                cx.notify();
            }),
        );
        let mut rows = vec![
            ui::row(
                theme,
                "models-aux-header",
                editor
                    .role
                    .and_then(label)
                    .unwrap_or_else(|| fl!("settings-models-aux")),
            )
            .description(fl!("settings-models-aux-note"))
            .control(back),
        ];
        if let Some(role) = editor.role {
            let start = editor.offset;
            let total = editor.choices.len();
            if total == 0 {
                rows.push(ui::row(
                    theme,
                    "models-aux-empty",
                    fl!("settings-models-aux-empty"),
                ));
            }
            for (index, &(pi, mi)) in editor.choices.iter().enumerate().skip(start).take(PAGE) {
                let Some(p) = saved.providers.get(pi) else {
                    continue;
                };
                let Some(m) = p.models.get(mi) else { continue };
                let choice = m.choice.clone();
                rows.push(
                    ui::row(
                        theme,
                        format!("models-aux-row-{index}"),
                        format!("{} · {}", p.alias, m.id),
                    )
                    .description(p.endpoint.clone())
                    .control(
                        ui::button(
                            theme,
                            format!("models-aux-pick-{index}"),
                            fl!("settings-models-aux-review"),
                            true,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.review_auxiliary(role, Some(choice.clone()), cx)
                        })),
                    ),
                );
            }
            if total > PAGE {
                let end = (start + PAGE).min(total);
                let mut row = ui::row(
                    theme,
                    "models-aux-page",
                    format!("{}–{} / {total}", start + 1, end),
                );
                for (id, title, offset) in [
                    (
                        "models-aux-prev",
                        fl!("settings-models-prev"),
                        start.checked_sub(PAGE),
                    ),
                    (
                        "models-aux-next",
                        fl!("settings-models-next"),
                        (end < total).then_some(end),
                    ),
                ] {
                    if let Some(offset) = offset {
                        row = row.control(ui::button(theme, id, title, true).on_click(
                            cx.listener(move |view, _, _, cx| {
                                if let Some(editor) = &mut view.models.auxiliary {
                                    editor.offset = offset;
                                    view.body_scroll.set_offset(point(px(0.), px(0.)));
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                }
                rows.push(row);
            }
        } else {
            for (role, choice) in preferences(prefs) {
                let Some(title) = label(role) else { continue };
                let summary = match choice {
                    None => fl!("settings-models-aux-unset"),
                    Some(id) => destination(saved, id).map_or_else(
                        || fl!("settings-models-review-expired"),
                        |(p, m)| format!("{} · {} · {}", p.alias, m.id, p.endpoint),
                    ),
                };
                let mut row =
                    ui::row(theme, format!("models-aux-{role}"), title).description(summary);
                if choice.is_some() {
                    row =
                        row.control(
                            ui::button(
                                theme,
                                format!("models-aux-clear-{role}"),
                                fl!("settings-models-aux-clear"),
                                true,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| view.review_auxiliary(role, None, cx),
                            )),
                        );
                }
                rows.push(
                    row.control(
                        ui::button(
                            theme,
                            format!("models-aux-edit-{role}"),
                            fl!("settings-models-aux-choose"),
                            true,
                        )
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.show_auxiliary(Some(role), cx)),
                        ),
                    ),
                );
            }
        }
        ui::rows_card(theme, rows)
    }
}
