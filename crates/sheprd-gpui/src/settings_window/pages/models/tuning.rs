//! Per-choice overrides. Keep the revision and opaque identity together for
//! the lifetime of the editor, even when a catalog changes elsewhere.
mod routing;

use super::{Operation, SettingsWindow, fl, ui};
use crate::{search_input::SearchInput, settings_window::pages::on_value};
use gpui::{prelude::*, *};
use sheprd_client::providers::{
    CacheRetention, Model, ProviderStreamTransport, ToolMode, Tuning, WireApi,
};

pub(super) struct Editor {
    revision: u64,
    choice: String,
    name: String,
    kind: String,
    context: Entity<SearchInput>,
    values: Tuning,
    picker: routing::Picker,
}

impl SettingsWindow {
    pub(super) fn tuning_button(
        &self,
        index: usize,
        kind: &str,
        model: &Model,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let kind = kind.to_owned();
        let choice = model.choice.clone();
        let values = model.tuning.clone();
        let name = model.id.clone();
        let advertised = model.advertised_context;
        ui::button(
            &self.theme,
            format!("models-tune-{index}"),
            fl!("settings-models-tune"),
            true,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            let context = cx.new(|cx| {
                let mut field = SearchInput::new(cx);
                field.set_appearance(view.config.ui.clone(), view.theme.clone(), cx);
                field.set_label(&fl!("settings-models-context"), cx);
                field.set_placeholder(
                    &advertised
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| fl!("settings-models-auto")),
                    cx,
                );
                if let Some(tokens) = values.context_window {
                    field.set_text_quiet(&tokens.to_string(), cx)
                }
                field
            });
            view.models.notice = None;
            view.models.tuning = Some(Editor {
                revision,
                choice: choice.clone(),
                kind: kind.clone(),
                name: name.clone(),
                context,
                values: values.clone(),
                picker: routing::Picker::default(),
            });
            view.body_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }))
    }

    fn save_tuning(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.models.tuning else {
            return;
        };
        let mut tuning = editor.values.clone();
        let text = editor.context.read(cx).text().trim();
        tuning.context_window = if text.is_empty() {
            None
        } else {
            let Some(window) = text
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=10_000_000).contains(n))
            else {
                self.models.notice = Some(fl!("settings-models-context-invalid"));
                cx.notify();
                return;
            };
            Some(window)
        };
        self.apply_tuning(tuning, cx);
    }

    fn tuning_select<T: Copy + PartialEq + 'static>(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        title: String,
        choices: &[(Option<T>, String)],
        current: Option<T>,
        set: fn(&mut Tuning, Option<T>),
    ) -> ui::Row {
        ui::row(&self.theme, id, title)
            .stacked()
            .control(ui::segmented(
                &self.theme,
                id,
                choices,
                Some(current),
                true,
                on_value(cx, move |view, value, _, cx| {
                    if let Some(editor) = &mut view.models.tuning {
                        set(&mut editor.values, value);
                        cx.notify();
                    }
                }),
            ))
    }

    pub(super) fn tuning_form(&self, editor: &Editor, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let mut rows = vec![];
        let values = &editor.values;
        if editor.kind == "custom" {
            rows.push(self.tuning_select(
                cx,
                "models-wire",
                fl!("settings-models-wire"),
                &[
                    (None, fl!("settings-models-auto")),
                    (
                        Some(WireApi::ChatCompletions),
                        fl!("settings-models-chat-completions"),
                    ),
                    (Some(WireApi::Responses), fl!("settings-models-responses")),
                ],
                values.wire_api,
                |v, value| {
                    if value != Some(WireApi::Responses)
                        && matches!(
                            v.stream_transport,
                            Some(
                                ProviderStreamTransport::Auto | ProviderStreamTransport::Websocket
                            )
                        )
                    {
                        v.stream_transport = None;
                    }
                    v.wire_api = value;
                },
            ));
        }
        let routing = self
            .models
            .saved
            .as_ref()
            .filter(|saved| saved.supports_routing);
        if routing.is_some() {
            let mut transports = vec![
                (None, fl!("settings-models-provider-default")),
                (
                    Some(ProviderStreamTransport::Sse),
                    fl!("settings-models-sse"),
                ),
            ];
            if editor.kind == "custom" && values.wire_api == Some(WireApi::Responses) {
                transports.push((
                    Some(ProviderStreamTransport::Websocket),
                    fl!("settings-models-websocket"),
                ));
                transports.push((
                    Some(ProviderStreamTransport::Auto),
                    fl!("settings-models-auto"),
                ));
            }
            rows.push(self.tuning_select(
                cx,
                "models-transport",
                fl!("settings-models-transport"),
                &transports,
                values.stream_transport,
                |v, value| v.stream_transport = value,
            ));
        }
        if editor.kind != "github-copilot" {
            rows.push(
                ui::row(theme, "models-context", fl!("settings-models-context"))
                    .description(fl!("settings-models-context-note"))
                    .stacked()
                    .control(div().w_full().child(editor.context.clone())),
            );
        }
        rows.push(self.tuning_select(
            cx,
            "models-tool-mode",
            fl!("settings-models-tools"),
            &[
                (None, fl!("settings-models-auto")),
                (Some(ToolMode::Native), fl!("settings-models-native")),
                (Some(ToolMode::Text), fl!("settings-models-text")),
                (Some(ToolMode::Off), fl!("settings-off")),
            ],
            values.tool_mode,
            |v, value| v.tool_mode = value,
        ));
        rows.push(
            ui::row(theme, "models-strict", fl!("settings-models-strict"))
                .stacked()
                .control(ui::segmented(
                    theme,
                    "models-strict-mode",
                    &[
                        (None, fl!("settings-models-auto")),
                        (Some(true), fl!("settings-on")),
                        (Some(false), fl!("settings-off")),
                    ],
                    Some(values.strict_tools),
                    true,
                    on_value(cx, |view, value, _, cx| {
                        if let Some(editor) = &mut view.models.tuning {
                            editor.values.strict_tools = value;
                            cx.notify()
                        }
                    }),
                )),
        );
        rows.push(self.tuning_select(
            cx,
            "models-cache",
            fl!("settings-models-cache"),
            &[
                (None, fl!("settings-models-auto")),
                (Some(CacheRetention::None), fl!("settings-off")),
                (Some(CacheRetention::Short), fl!("settings-models-short")),
                (Some(CacheRetention::Long), fl!("settings-models-long")),
            ],
            values.cache_retention,
            |v, value| v.cache_retention = value,
        ));
        if let Some(saved) = routing {
            rows.extend(self.fallback_rows(editor, saved, cx));
        }
        div()
            .child(ui::section(theme, &editor.name, None))
            .child(ui::rows_card(theme, rows))
            .child(
                div()
                    .mt(px(10.))
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        ui::button(
                            theme,
                            "models-tuning-cancel",
                            fl!("chat-sign-in-cancel"),
                            true,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.models.tuning = None;
                            view.models.notice = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        ui::button(
                            theme,
                            "models-tuning-save",
                            fl!("settings-models-apply"),
                            true,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.save_tuning(cx))),
                    ),
            )
    }
}
