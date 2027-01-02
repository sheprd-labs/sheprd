//! Drawing for the Config file page.
// i18n: migrated
use super::SettingsWindow;
use crate::{
    config::{Config, FontConfig, Part, Problem, Quotes, Theme, Trouble, corners, mix},
    direction::Logical,
    i18n::{Localize, fl},
    multiline_input::{CodeLook, Ink, visual_rows},
    settings_window::ui,
};
use gpui::{prelude::*, *};
use std::collections::BTreeMap;

const SIZE: f32 = 12.5;
/// A message's line height, and the room above and below its text.
const NOTE_LINE: f32 = 17.;
const NOTE_PADDING: f32 = 5.;
const NOTE_GAP: f32 = 4.;
/// What of a note's width is not its text: its padding, and its button's
/// room. Fixed, as the room it needs is known before it is laid out.
const NOTE_SIDES: f32 = 20.;
const NOTE_BUTTON: f32 = 96.;

/// A problem's message with the room it takes under its line.
struct Note {
    index: usize,
    line: usize,
    /// From the top of the line's room.
    top: f32,
    height: f32,
    text: String,
}

fn color(theme: &Theme, error: bool) -> u32 {
    theme.ink(theme.palette[if error { 1 } else { 3 }])
}

impl SettingsWindow {
    fn problem_text(&self, problem: &Problem) -> String {
        match &problem.trouble {
            Trouble::Syntax(error) => fl!("config-file-syntax", error = one_line(error)),
            Trouble::Refused(_)
                if !self.config_file.show_secrets && self.config_secret(&problem.range) =>
            {
                fl!("config-file-refused-hidden")
            }
            Trouble::Refused(crate::Error::Toml(error)) => {
                fl!("config-file-refused", error = one_line(error.message()))
            }
            Trouble::Refused(error) => {
                fl!("config-file-refused", error = one_line(&error.localize()))
            }
            Trouble::Quotes(Quotes::AroundNumber) => fl!("config-file-quoted-number"),
            Trouble::Quotes(Quotes::AroundSwitch) => fl!("config-file-quoted-switch"),
            Trouble::Quotes(Quotes::Missing) => fl!("config-file-unquoted"),
            Trouble::Unknown {
                meant: Some(name), ..
            } => {
                fl!("config-file-unknown-meant", name = name)
            }
            Trouble::Unknown { .. } => fl!("config-file-unknown"),
        }
    }

    fn notes(&self, width: Pixels, window: &Window) -> Vec<Note> {
        let font = self.ui_font();
        let mut room = BTreeMap::new();
        self.config_file
            .problems
            .iter()
            .enumerate()
            .map(|(index, problem)| {
                let text = self.problem_text(problem);
                let button = if problem.fix.is_some() {
                    NOTE_BUTTON
                } else {
                    0.
                };
                let width = (width - px(NOTE_SIDES + button)).max(px(80.));
                let rows = visual_rows(&text, font.font(), 12., width, window);
                let height = rows as f32 * NOTE_LINE + 2. * NOTE_PADDING;
                let line = problem.line(&self.config_file.seen);
                let used: &mut f32 = room.entry(line).or_default();
                let top = *used + NOTE_GAP;
                *used = top + height;
                Note {
                    index,
                    line,
                    top,
                    height,
                    text,
                }
            })
            .collect()
    }

    fn code_look(&self, notes: &[Note]) -> CodeLook {
        let theme = &self.theme;
        let page = &self.config_file;
        let inks = page
            .outline
            .parts
            .iter()
            .map(|(range, part)| {
                let ink = match part {
                    Part::Comment => Ink::Color(theme.ink(theme.muted)),
                    Part::Section => Ink::Color(theme.ink(theme.palette[5])),
                    Part::Name => Ink::Color(theme.ink(theme.palette[4])),
                    Part::Text => Ink::Color(theme.ink(theme.palette[2])),
                    Part::Literal => Ink::Color(theme.ink(theme.palette[3])),
                    Part::Secret if page.show_secrets => Ink::Color(theme.ink(theme.palette[2])),
                    Part::Secret => Ink::Hidden,
                };
                (range.clone(), ink)
            })
            .collect();
        let mut look = CodeLook {
            inks,
            ..CodeLook::default()
        };
        if let Some(Some(line)) = page.found {
            look.tints.insert(line, theme.primary_wash());
        }
        for note in notes {
            let error = page.problems[note.index].is_error();
            // An error on a line outranks the warnings there.
            if error || !look.tints.contains_key(&note.line) {
                let tint = mix(theme.surface, color(theme, error), 14);
                look.tints.insert(note.line, tint);
            }
            look.rooms
                .insert(note.line, note.top + note.height + NOTE_GAP);
        }
        look
    }

    pub(in crate::settings_window) fn render_config_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme.clone();
        let page = div()
            .debug_selector(|| "config-file-editor".into())
            .flex_1()
            .min_h(px(260.))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(24.))
            .py(px(18.));
        let Some(fields) = &self.config_file.fields else {
            return page.child(fl!("config-file-loading"));
        };
        let (text, find) = (fields.text.clone(), fields.find.clone());
        let heading = div()
            .row()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(fl!("config-file-section")),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme.subtext()))
                            .child(fl!("config-file-lead")),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "config-file-find".into())
                    .w(px(240.))
                    .flex_none()
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "enter" {
                            cx.stop_propagation();
                            this.find_in_config(true, cx);
                        }
                    }))
                    .child(find.clone()),
            );
        if let Some(failed) = self.config_file.failed.clone() {
            return page.child(heading).child(
                ui::card(&theme).child(
                    div()
                        .row()
                        .items_center()
                        .gap(px(12.))
                        .py(px(10.))
                        .child(div().flex_1().min_w_0().child(failed))
                        .child(
                            ui::button(&theme, "config-file-retry", fl!("config-file-retry"), true)
                                .on_click(cx.listener(|this, _, _, cx| this.read_config_file(cx))),
                        ),
                ),
            );
        }
        if self.config_file.saved.is_none() {
            return page.child(heading).child(fl!("config-file-loading"));
        }
        find.update(cx, |input, cx| {
            input.set_appearance(self.ui_font().clone(), theme.clone(), cx)
        });
        let width = text.read(cx).text_width().unwrap_or(px(640.));
        let notes = self.notes(width, window);
        let look = self.code_look(&notes);
        let face = FontConfig {
            size: SIZE,
            line_height_multiple: Some(1.6),
            ..self.config.terminal.clone()
        };
        text.update(cx, |input, cx| {
            input.set_label(fl!("config-file-text"));
            input.set_appearance(face, theme.clone(), cx);
            input.set_code(look, cx);
        });
        let notes: Vec<_> = notes
            .into_iter()
            .filter_map(|note| {
                let top = text.read(cx).room_top(note.line)?;
                Some(self.render_note(note, top, cx))
            })
            .collect();
        let editor = div()
            .flex_1()
            .min_h(px(140.))
            .overflow_hidden()
            .rounded(px(corners::PANEL))
            .border_1()
            .border_color(rgb(theme.active))
            .bg(rgb(theme.surface))
            .py(px(8.))
            .pr(px(10.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(text)
                    .children(notes),
            );
        page.child(heading)
            .children(self.render_config_elsewhere(cx))
            .child(editor)
            .children(self.render_config_setting(cx))
            .child(self.render_config_actions(cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "s" && crate::actions::edit_modifiers(key.modifiers) {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.save_config_file(cx);
                }
            }))
    }

    fn render_note(&self, note: Note, top: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = &self.theme;
        let problem = &self.config_file.problems[note.index];
        let color = color(theme, problem.is_error());
        let index = note.index;
        div()
            .id(("config-file-problem", index))
            .debug_selector(move || format!("config-file-problem-{index}"))
            .absolute()
            .left(px(44.))
            .right_0()
            .top(top + px(note.top))
            .h(px(note.height))
            .row()
            .items_center()
            .gap(px(8.))
            .px(px(NOTE_SIDES / 2.))
            .rounded(px(corners::CONTROL))
            .bg(rgb(mix(theme.surface, color, 22)))
            .text_size(px(12.))
            .line_height(px(NOTE_LINE))
            .cursor_default()
            // A click here does not move the caret under it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex_1().min_w_0().child(note.text))
            .when(problem.fix.is_some(), |note| {
                note.child(
                    ui::button(
                        theme,
                        format!("config-file-fix-{index}"),
                        fl!("config-file-fix"),
                        true,
                    )
                    .py(px(0.))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.fix_config_problem(index, cx)),
                    ),
                )
            })
    }

    fn render_config_elsewhere(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.config_file.elsewhere.as_ref()?;
        let theme = &self.theme;
        let button = |id, label, keep, cx: &mut Context<Self>| {
            ui::button(theme, id, label, true)
                .on_click(cx.listener(move |this, _, _, cx| this.settle_config_change(keep, cx)))
        };
        Some(
            div()
                .debug_selector(|| "config-file-elsewhere".into())
                .row()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(corners::CONTROL))
                .bg(rgb(mix(theme.surface, color(theme, false), 18)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .child(fl!("config-file-elsewhere")),
                )
                .child(button(
                    "config-file-elsewhere-load",
                    fl!("config-file-elsewhere-load"),
                    false,
                    cx,
                ))
                .child(button(
                    "config-file-elsewhere-keep",
                    fl!("config-file-elsewhere-keep"),
                    true,
                    cx,
                )),
        )
    }

    /// What the setting at the caret does, and a way back to its default.
    fn render_config_setting(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = &self.theme;
        let key = self.config_setting(cx)?.to_owned();
        let about = Config::described().get(&key);
        Some(
            div()
                .debug_selector(|| "config-file-setting".into())
                .row()
                .items_center()
                .gap(px(12.))
                .px(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).truncate().child(key))
                        .children(about.map(|about| {
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .line_clamp(2)
                                .text_color(rgb(theme.subtext()))
                                .child(SharedString::from(about.clone()))
                        })),
                )
                .child(
                    ui::button(
                        theme,
                        "config-file-use-default",
                        fl!("config-file-use-default"),
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.use_config_default(cx))),
                ),
        )
    }

    fn render_config_actions(&self, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let page = &self.config_file;
        let errors = page
            .problems
            .iter()
            .filter(|found| found.is_error())
            .count();
        let warnings = page.problems.len() - errors;
        let (status, tone) = if page.found == Some(None) {
            (fl!("config-file-find-none"), theme.subtext())
        } else if page.saving.is_some() {
            (fl!("config-file-saving"), theme.subtext())
        } else if page.checking.is_some() && page.problems.is_empty() {
            (fl!("config-file-checking"), theme.subtext())
        } else {
            let tone = match (errors, warnings) {
                (0, 0) => theme.subtext(),
                (errors, _) => color(theme, errors > 0),
            };
            (
                fl!("config-file-problems", errors = errors, warnings = warnings),
                tone,
            )
        };
        let edited = self.config_file_edited(cx);
        let can_save = self.can_save_config(cx);
        let has_secrets = page
            .outline
            .parts
            .iter()
            .any(|(_, part)| *part == Part::Secret);
        div()
            .row()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| "config-file-status".into())
                    .flex_1()
                    .min_w(px(160.))
                    .text_color(rgb(tone))
                    .child(status),
            )
            .when(has_secrets, |row| {
                let label = if page.show_secrets {
                    fl!("config-file-hide-secrets")
                } else {
                    fl!("config-file-show-secrets")
                };
                row.child(
                    ui::button(theme, "config-file-secrets", label, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.config_file.show_secrets = !this.config_file.show_secrets;
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                ui::button(theme, "config-file-undo", fl!("config-file-undo"), edited).when(
                    edited,
                    |button| {
                        button.on_click(cx.listener(|this, _, _, cx| this.undo_config_edits(cx)))
                    },
                ),
            )
            .child(
                ui::primary_button(theme, "config-file-save", fl!("config-file-save"), can_save)
                    .when(can_save, |button| {
                        button.on_click(cx.listener(|this, _, _, cx| this.save_config_file(cx)))
                    }),
            )
    }
}

/// A parser's message, whose rows would not fit the room measured for it.
fn one_line(text: &str) -> String {
    sheprd_client::text::safe_text(&text.split_whitespace().collect::<Vec<_>>().join(" "), 300)
}
