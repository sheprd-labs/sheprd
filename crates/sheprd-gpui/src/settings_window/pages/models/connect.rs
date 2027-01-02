//! A draft owns its masked input. It never points at a credential from
//! another provider, and changing the destination clears typed credentials.
use super::{Operation, SettingsWindow, fl, ui};
use crate::search_input::{Changed, SearchInput};
use gpui::{prelude::*, *};
use sheprd_client::providers::{Draft, Preset, Provider};

pub(super) struct Form {
    pub(super) preset: Preset,
    pub(super) id: Option<String>,
    has_key: bool,
    original_manual: Vec<String>,
    pub(super) alias: Entity<SearchInput>,
    pub(super) endpoint: Entity<SearchInput>,
    pub(super) key: Entity<SearchInput>,
    pub(super) models: Entity<SearchInput>,
    _changed: Vec<Subscription>,
}

pub(super) fn trusted_login(kind: &str, link: &str) -> bool {
    let Ok(url) = url::Url::parse(link) else {
        return false;
    };
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    match (kind, url.host_str()) {
        ("github-copilot", Some("github.com")) => url.path() == "/login/device",
        ("openai-codex", Some("auth.openai.com")) => url.path() == "/oauth/authorize",
        ("kimi-code", Some("auth.kimi.com" | "www.kimi.com" | "kimi.com")) => true,
        _ => false,
    }
}

impl Form {
    pub(super) fn oauth_origin(&self, cx: &App) -> String {
        let address = self.endpoint.read(cx).text();
        if self.preset.kind == "github-copilot" {
            fl!("settings-models-copilot-origin", endpoint = address)
        } else {
            address.to_owned()
        }
    }

    pub(super) fn draft(&self, cx: &App) -> Option<Draft> {
        let alias = self.alias.read(cx).text().trim();
        let endpoint = self.endpoint.read(cx).text().trim();
        let models = self.models.read(cx).text();
        if ![alias, endpoint, models]
            .into_iter()
            .all(super::safe_identity)
        {
            return None;
        }
        let manual = if models == self.original_manual.join(", ") {
            self.original_manual.clone()
        } else {
            models
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let key = self.key.read(cx).text().trim();
        Some(Draft {
            id: self.id.clone(),
            alias: alias.into(),
            kind: self.preset.kind.clone(),
            endpoint: endpoint.into(),
            key: (!key.is_empty()).then(|| key.to_owned()),
            models: manual,
        })
    }
}

impl SettingsWindow {
    pub(super) fn edit_model_provider(
        &mut self,
        preset: Preset,
        provider: Option<&Provider>,
        cx: &mut Context<Self>,
    ) {
        self.models.clear_form(cx);
        self.models.notice = None;
        let mut input = |label: String, hint: String, text: &str, secret: bool| {
            cx.new(|cx| {
                let mut field = SearchInput::new(cx);
                field.set_appearance(self.config.ui.clone(), self.theme.clone(), cx);
                field.set_label(&label, cx);
                field.set_placeholder(&hint, cx);
                field.set_masked(secret, cx);
                field.set_text_quiet(text, cx);
                field
            })
        };
        let name = provider.map_or(preset.name.as_str(), |p| &p.alias);
        let address = provider.map_or(preset.endpoint.as_str(), |p| &p.endpoint);
        let alias = input(
            fl!("settings-models-alias"),
            preset.name.clone(),
            name,
            false,
        );
        let endpoint = input(
            fl!("settings-models-endpoint"),
            fl!("settings-models-address"),
            address,
            false,
        );
        let key = input(
            fl!("settings-models-key"),
            fl!("settings-models-key"),
            "",
            true,
        );
        let manual = provider.map(|p| p.manual.join(", ")).unwrap_or_default();
        let models = input(
            fl!("settings-models-ids"),
            fl!("settings-models-ids-hint"),
            &manual,
            false,
        );
        let mut changed = Vec::new();
        for field in [&alias, &endpoint, &key, &models] {
            let reset = field == &endpoint;
            changed.push(cx.subscribe(field, move |view, _, _: &Changed, cx| {
                if reset && let Some(form) = &view.models.form {
                    form.key.update(cx, SearchInput::clear_secret);
                }
                if view.models.notice.take().is_some() {
                    cx.notify()
                }
            }));
        }
        self.models.form = Some(Form {
            preset,
            id: provider.map(|p| p.id.clone()),
            has_key: provider.is_some_and(|p| p.has_key),
            original_manual: provider.map(|p| p.manual.clone()).unwrap_or_default(),
            alias,
            endpoint,
            key,
            models,
            _changed: changed,
        });
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn submit_provider(&mut self, test: bool, cx: &mut Context<Self>) {
        let (Some(form), Some(saved)) = (&self.models.form, &self.models.saved) else {
            return;
        };
        if form.alias.read(cx).text().trim().is_empty()
            || form.endpoint.read(cx).text().trim().is_empty()
        {
            self.models.notice = Some(fl!("settings-models-incomplete"));
            cx.notify();
            return;
        }
        let revision = saved.revision;
        let Some(draft) = form.draft(cx) else {
            self.models.notice = Some(fl!("settings-models-unsafe-text"));
            cx.notify();
            return;
        };
        let op = if form.preset.auth == "oauth" {
            Operation::Oauth { revision, draft }
        } else if test {
            Operation::Test { revision, draft }
        } else {
            Operation::Save { revision, draft }
        };
        self.run_models(op, cx);
    }

    pub(super) fn provider_form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let oauth = form.preset.auth == "oauth";
        let manual_only = self.host.is_some() && oauth && form.preset.kind == "openai-codex";
        let field = |input: &Entity<SearchInput>| div().w_full().min_w_0().child(input.clone());
        let mut rows = vec![
            ui::row(theme, "models-alias", fl!("settings-models-alias"))
                .stacked()
                .control(field(&form.alias)),
        ];
        let endpoint = ui::row(theme, "models-endpoint", fl!("settings-models-endpoint"));
        if oauth {
            rows.push(endpoint.description(form.oauth_origin(cx)));
        } else {
            rows.push(
                endpoint
                    .description(fl!("settings-models-origin"))
                    .stacked()
                    .control(field(&form.endpoint)),
            );
            let note = if self.host.is_some() {
                fl!("settings-models-host-key")
            } else if form.has_key {
                fl!("settings-models-keep-key")
            } else if form.preset.auth == "optional_key" {
                fl!("settings-models-optional")
            } else {
                fl!("settings-models-key-help")
            };
            rows.push(
                ui::row(theme, "models-key", fl!("settings-models-key"))
                    .description(note)
                    .stacked()
                    .control(field(&form.key)),
            );
        }
        rows.push(
            ui::row(theme, "models-ids", fl!("settings-models-ids"))
                .description(if form.id.is_some() {
                    fl!("settings-models-replace-ids")
                } else {
                    fl!("settings-models-ids-note")
                })
                .stacked()
                .control(field(&form.models)),
        );
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(
                ui::button(theme, "models-discard", fl!("chat-sign-in-cancel"), true).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.models.clear_form(cx);
                        view.models.notice = None;
                        view.models.adding = view
                            .models
                            .saved
                            .as_ref()
                            .is_some_and(|s| s.providers.is_empty());
                        cx.notify();
                    }),
                ),
            )
            .when(oauth && form.preset.kind == "openai-codex", |buttons| {
                buttons.child(
                    ui::button(theme, "models-manual", fl!("settings-models-manual"), true)
                        .on_click(cx.listener(|view, _, _, cx| view.start_manual(cx))),
                )
            })
            .when(!oauth && form.preset.supports_oauth, |buttons| {
                buttons.child(
                    ui::button(
                        theme,
                        "models-oauth",
                        fl!("settings-chat-agent-sign-in"),
                        true,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        let Some(form) = &view.models.form else {
                            return;
                        };
                        let Some(saved) = &view.models.saved else {
                            return;
                        };
                        if form.endpoint.read(cx).text().trim() != form.preset.endpoint {
                            view.models.notice = Some(fl!("settings-models-fixed-origin"));
                            cx.notify();
                            return;
                        }
                        form.key.update(cx, SearchInput::clear_secret);
                        let Some(draft) = form.draft(cx) else {
                            view.models.notice = Some(fl!("settings-models-unsafe-text"));
                            cx.notify();
                            return;
                        };
                        view.run_models(
                            Operation::Oauth {
                                revision: saved.revision,
                                draft,
                            },
                            cx,
                        );
                    })),
                )
            })
            .when(!oauth, |buttons| {
                buttons.child(
                    ui::button(theme, "models-test", fl!("settings-models-test"), true)
                        .on_click(cx.listener(|view, _, _, cx| view.submit_provider(true, cx))),
                )
            })
            .when(!manual_only, |buttons| {
                buttons.child(
                    ui::button(
                        theme,
                        "models-save",
                        if oauth {
                            fl!("settings-chat-agent-sign-in")
                        } else {
                            fl!("settings-models-save")
                        },
                        true,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.submit_provider(false, cx))),
                )
            });
        div()
            .child(ui::section(theme, &form.preset.name, None))
            .child(ui::rows_card(theme, rows))
            .child(div().mt(px(10.)).flex().justify_end().child(buttons))
            .children(self.import_options(form, cx))
    }
}
