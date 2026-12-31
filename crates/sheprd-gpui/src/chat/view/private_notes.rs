//! Plain text outside the message parser. Notes cannot run directives,
//! supply suggestions, or become part of the agent's answer.
use super::{Hues, team};
use crate::{
    SheprdWindow,
    chat::{chats::ChatPane, text::clock},
    config::{corners, mix},
    i18n::fl,
    notifications::safe_text,
    space_origin::{OriginKind, OriginTarget, SpaceOrigin},
};
use gpui::{prelude::*, *};
use sheprd_chat_protocol::{Command, PrivateNote};

impl SheprdWindow {
    pub(super) fn private_note_banner(
        &self,
        chat: &ChatPane,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let notes = &chat.session.transcript().private_notes;
        let note = notes.iter().find(|n| n.pinned)?;
        Some(self.note_card(chat, note, true, cx))
    }

    pub(super) fn private_note_rows(
        &self,
        chat: &ChatPane,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let t = chat.session.transcript();
        let mut notes = t
            .private_notes
            .iter()
            .filter(|note| t.note_row(note) == index)
            .peekable();
        notes.peek()?;
        Some(
            self.chat_column(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .py(px(8.))
                    .children(notes.map(|n| self.note_card(chat, n, false, cx))),
            ),
        )
    }

    fn note_card(
        &self,
        chat: &ChatPane,
        note: &PrivateNote,
        banner: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = &self.theme;
        let accent = Hues::of(theme).purple;
        let muted = theme.muted;
        let small = self.chat_small_text();
        let id = note.id;
        let pinned = note.pinned;
        let pane = chat.target.pane_id.clone();
        let pending = chat.session.pinning_note();
        let title = if banner {
            safe_text(&note.text, 180)
        } else {
            fl!("chat-private-note")
        };
        let action = if pending {
            fl!("chat-note-saving")
        } else if pinned {
            fl!("chat-note-unpin")
        } else {
            fl!("chat-note-pin")
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(rgb(accent))
            .child(
                svg()
                    .path(if banner {
                        "icons/pin.svg"
                    } else {
                        "icons/lock.svg"
                    })
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(clock(note.posted_ms).map(|time| div().text_color(rgb(muted)).child(time)))
            .when(!chat.session.transcript().read_only, |row| {
                let button = team::button(
                    theme,
                    small,
                    format!("chat-note-pin-{banner}-{}", id.0),
                    action,
                    team::Weight::Plain,
                );
                row.child(if pending {
                    button.opacity(0.6)
                } else {
                    button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.chat_send(
                            &pane,
                            Command::PinPrivateNote {
                                id,
                                pinned: !pinned,
                            },
                            cx,
                        );
                    }))
                })
            });
        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(12.))
            .py(px(9.))
            .bg(rgb(mix(theme.background, accent, 10)))
            .border_color(rgb(mix(theme.background, accent, 36)))
            .map(|card| {
                if banner {
                    card.border_b_1()
                } else {
                    card.rounded(px(corners::PANEL)).border_1()
                }
            })
            .text_size(small)
            .child(header)
            .when(!banner, |card| {
                card.child(
                    div()
                        .text_size(px(self.chat_text_size()))
                        .text_color(rgb(theme.foreground))
                        .whitespace_normal()
                        .child(note.text.clone()),
                )
            })
            .child(self.private_note_source(chat, note, banner, cx))
    }

    fn private_note_source(
        &self,
        chat: &ChatPane,
        note: &PrivateNote,
        banner: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let candidates = || {
            self.chats
                .origin_candidates()
                .filter(|source| source.target.route == chat.target.route)
        };
        let source = candidates()
            .find(|s| s.chat_target == note.from)
            .or_else(|| {
                let id = note.thread?;
                candidates().find(|s| {
                    s.session
                        .transcript()
                        .thread
                        .as_ref()
                        .is_some_and(|t| t.id == id)
                })
            });
        let name = source
            .and_then(|s| self.creator_title(s, cx))
            .or_else(|| note.agent.map(|agent| agent.display_name().to_owned()))
            .unwrap_or_else(|| fl!("chat-note-agent"));
        let label = fl!("chat-note-from", name = name.clone());
        let line = div()
            .text_color(rgb(self.theme.muted))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(banner, |line| line.child(fl!("chat-private-note")));
        let Some(source) = source else {
            return line.child(div().truncate().child(label));
        };
        let origin = SpaceOrigin {
            kind: OriginKind::Chat,
            identifier: name,
            title: None,
            target: OriginTarget::Chat(Box::new(source.target.clone())),
        };
        line.child(
            div()
                .id(SharedString::from(format!(
                    "chat-note-source-{banner}-{}",
                    note.id.0
                )))
                .role(Role::Button)
                .aria_label(label.clone())
                .truncate()
                .cursor_pointer()
                .text_color(rgb(Hues::of(&self.theme).purple))
                .hover(|line| line.underline())
                .child(format!("{label} ↗"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_space_origin(&origin, window, cx);
                })),
        )
    }
}
