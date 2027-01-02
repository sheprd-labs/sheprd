//! Sub-agents and background shells the agent left running, said in words
//! on the working row ("2 sub-agents · 1 background shell"), and a table of
//! each one under it: what it is, how long it has run, and how it ended.
//! Shells outlive turns, so the row stays while anything still runs after
//! the agent goes idle, and clears once everything is done.

use super::{layout::Look, rail::activity::elapsed};
use crate::{SheprdWindow, chat::chats::ChatPane, i18n::fl, motion};
use gpui::{prelude::*, *};
use sheprd_chat_protocol::{Activity, ActivityKind, ActivityState, Transcript};

/// Rows the table shows before it scrolls.
const ROWS: usize = 8;

/// The working row needs only counts, even for a long list of finished jobs.
fn summary(transcript: &Transcript) -> Option<String> {
    let running = transcript.running();
    if running.total() == 0 {
        return None;
    }
    let summary = [
        (running.subagents > 0).then(|| fl!("chat-running-subagents", count = running.subagents)),
        (running.shells > 0).then(|| fl!("chat-running-shells", count = running.shells)),
        (running.monitors > 0).then(|| fl!("chat-running-monitors", count = running.monitors)),
        (running.other > 0).then(|| fl!("chat-running-tasks", count = running.other)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ");
    Some(summary)
}

/// Keep each row tied to its activity, even as newly finished jobs change
/// the order. The launching tool can finish before a background job does.
fn rows(transcript: &Transcript) -> Vec<&Activity> {
    let group = super::rail::activity::Group::ordered(transcript.activities.iter());
    let mut rows = group.running;
    rows.extend(group.ended);
    rows
}

/// The word for how an activity stands, and the color it is shown in.
fn outcome(state: ActivityState, look: &Look<'_>) -> (String, u32) {
    let theme = look.theme;
    match state {
        // As a running call's card says it.
        ActivityState::Running => (fl!("chat-running-running"), theme.ink(theme.palette[3])),
        ActivityState::Finished => (fl!("chat-running-done"), theme.ink(theme.palette[2])),
        ActivityState::Failed => (fl!("chat-running-failed"), theme.ink(theme.palette[1])),
        ActivityState::Killed => (fl!("chat-running-stopped"), theme.muted),
    }
}

fn icon(kind: ActivityKind) -> &'static str {
    match kind {
        ActivityKind::Subagent => "icons/fan-out.svg",
        ActivityKind::Shell => "icons/terminal.svg",
        ActivityKind::Monitor => "icons/search.svg",
        ActivityKind::Other => "icons/pulse.svg",
    }
}

/// The working row's height, which this row matches so nothing moves.
fn row_height(look: &Look<'_>) -> f32 {
    small(look) * 1.6 + 8.
}

fn small(look: &Look<'_>) -> f32 {
    (look.text - 1.).max(10.)
}

impl SheprdWindow {
    /// The working row with what still runs said after it, or alone, with
    /// its own pulse, once the agent is idle.
    pub(super) fn render_chat_running_row(
        &self,
        chat: &ChatPane,
        working: Option<Div>,
        idle: bool,
        rail_shows: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let look = self.chat_look();
        let Some(summary) = summary(chat.session.transcript()) else {
            return working;
        };
        let theme = look.theme;
        let open = chat.running.is_open();
        let pane = chat.target.pane_id.clone();
        let text = if idle {
            fl!("chat-running-still", summary = summary)
        } else {
            summary
        };
        let words = div()
            .id("chat-running")
            .debug_selector(|| "chat-running".into())
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .h(px(row_height(&look)))
            .text_size(px(small(&look)))
            .text_color(rgb(theme.subtext()))
            .when(!rail_shows, |words| {
                words
                    .cursor_pointer()
                    .hover(|words| words.text_color(rgb(theme.foreground)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(chat) = this.chats.pane_mut(&pane) {
                            let open = !chat.running.is_open();
                            chat.running.set(open, motion::now(), false);
                        }
                        cx.notify();
                    }))
            })
            .when(idle, |words| {
                words.child(super::working::pulse(
                    "chat-running-pulse",
                    theme.primary(),
                    &look,
                ))
            })
            .when(!idle, |words| {
                words.child(div().text_color(rgb(theme.muted)).child("\u{b7}"))
            })
            .child(div().min_w_0().truncate().child(text))
            .when(!rail_shows, |words| {
                words.child(
                    svg()
                        .flex_none()
                        .size(px(10.))
                        .path(if open {
                            "icons/chevron-down.svg"
                        } else {
                            "icons/chevron-right.svg"
                        })
                        .text_color(rgb(theme.muted)),
                )
            });
        Some(match working.filter(|_| !idle) {
            Some(working) => div()
                .flex()
                .items_center()
                .min_w_0()
                .pr(px(16.))
                .child(working.flex_none().max_w(relative(0.6)))
                .child(words),
            None => div().flex().items_center().px(px(16.)).child(words),
        })
    }

    /// The table of what runs and what ended, opened from the row; it grows
    /// in and shrinks out, from where it is when turned around. The rail
    /// lists the same work, so the table only stands in for it.
    pub(super) fn render_chat_running_table(
        &self,
        chat: &ChatPane,
        rail_shows: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if rail_shows {
            return None;
        }
        let look = self.chat_look();
        let now = motion::now();
        let shown = chat.running.shown(now);
        let transcript = chat.session.transcript();
        if shown <= 0. || !transcript.activities.iter().any(Activity::is_running) {
            return None;
        }
        let activities = rows(transcript);
        let now_ms = crate::chat::now_ms();
        let controls = activities
            .iter()
            .any(|activity| chat.can_stop_activity(activity));
        let slot = || div().flex_none().w(px(18.));
        let theme = look.theme;
        let size = small(&look);
        let line = row_height(&look);
        let visible = activities.len().min(ROWS);
        let full = line * (visible as f32 + 1.) + 6.;
        let header = |label: String| div().text_color(rgb(theme.muted)).child(label);
        let status = px(size * 6.5);
        let rows = activities.into_iter().enumerate().map(|(index, row)| {
            let stopping = chat.session.stopping(&row.call_id);
            let (word, color) = if stopping {
                (fl!("chat-running-stopping"), theme.muted)
            } else {
                outcome(row.state, &look)
            };
            div()
                .debug_selector(move || format!("chat-running-row-{index}"))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(line))
                .when(row.state != ActivityState::Running, |row| row.opacity(0.65))
                .child(
                    svg()
                        .flex_none()
                        .size(px(size))
                        .path(icon(row.kind))
                        .text_color(rgb(theme.subtext())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme.foreground))
                                .child(crate::notifications::safe_text(&row.label, 200)),
                        )
                        .children(row.detail.as_ref().filter(|_| !stopping).map(|detail| {
                            let detail = crate::notifications::safe_text(detail, 200);
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme.muted))
                                .child(format!("\u{b7} {detail}"))
                        })),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme.muted))
                        .child(elapsed(row, now_ms)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(status)
                        .flex()
                        .justify_end()
                        .text_color(rgb(color))
                        .child(word),
                )
                .when(controls, |line| {
                    line.child(slot().when(chat.can_stop_activity(row), |slot| {
                        slot.child(self.chat_rail_stop(chat, row, cx))
                    }))
                })
        });
        let table = div()
            .debug_selector(|| "chat-running-table".into())
            .flex()
            .flex_col()
            .mx(px(16.))
            .pt(px(4.))
            .border_t_1()
            .border_color(rgb(theme.active))
            .text_size(px(size))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(line))
                    .text_size(px(size - 1.))
                    .child(div().flex_none().w(px(size)))
                    .child(div().flex_1().child(header(fl!("chat-running-what"))))
                    .child(header(fl!("chat-running-time")))
                    .child(
                        div()
                            .w(status)
                            .flex()
                            .justify_end()
                            .child(header(fl!("chat-running-status"))),
                    )
                    .when(controls, |header| header.child(slot())),
            )
            .child(
                div()
                    .id("chat-running-rows")
                    .flex()
                    .flex_col()
                    .max_h(px(line * ROWS as f32))
                    .overflow_y_scroll()
                    .children(rows),
            );
        Some(
            div()
                .overflow_hidden()
                .max_h(px(full * shown))
                .opacity(shown)
                .child(table)
                .when(chat.running.moving(now), |frame| {
                    // Draws the next frame while it is still moving.
                    frame.child(
                        canvas(
                            |_, window, _| window.request_animation_frame(),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_0(),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests;
