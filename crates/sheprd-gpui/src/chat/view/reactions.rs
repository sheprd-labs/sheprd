//! Message reactions share one control. The chat layout decides whether it
//! belongs in the text column, beside it, or on the surrounding bubble.

use crate::chat::{chats::ChatPane, view::layout::Side};
use crate::{
    SheprdWindow,
    config::{ChatLayoutMode, corners},
    i18n::fl,
};
use gpui::{prelude::*, *};
use sheprd_chat_protocol::{Command, Cursor, Entry, EntryId, EntryKind, reaction::ReplyReaction};

impl SheprdWindow {
    fn react_to_reply(
        &mut self,
        pane: &str,
        reply: EntryId,
        cursor: Cursor,
        reaction: ReplyReaction,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.chats.pane_mut(pane) else {
            return;
        };
        if chat.next.reaction_picker.take() != Some(cursor)
            || !chat.can_react(reply)
            || chat.session.since() != Some(cursor)
        {
            cx.notify();
            return;
        }
        let origin = chat.target.origin(cx);
        // A pending reaction hides suggestions only until its acknowledgement.
        // The delivered prompt itself retires them, so rejection needs no undo.
        let command = Command::React {
            reaction,
            reply,
            cursor,
            origin,
        };
        chat.error = match crate::day_journal::send_chat(chat, command) {
            Ok(_) => {
                chat.history
                    .push(reaction.prompt(), chat.session.transcript());
                chat.autopilot.person_sent();
                crate::chat::autopilot::forget(&chat.chat_target);
                None
            }
            Err(error) => Some(crate::i18n::Localize::localize(&error)),
        };
        cx.notify();
    }

    pub(super) fn chat_reaction(
        &self,
        chat: &ChatPane,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let id = entry.id.0;
        let agent_reply = matches!(entry.kind, EntryKind::Agent { .. });
        let offered = agent_reply && chat.next.reaction_target == Some(entry.id);
        let badge = chat.reactions.badge(entry.id).or_else(|| {
            // Feedback while the prompt is crossing the connection. A
            // rejection clears it, and replay only uses delivered prompts.
            if !offered {
                return None;
            }
            let (reply, reaction) = chat.session.pending_reaction()?;
            (reply == entry.id).then(|| reaction.badge())
        });
        let base = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .h(px(24.))
            .px(px(7.))
            .text_size(px(14.))
            .text_color(rgb(self.theme.foreground));
        if let Some(reaction) = badge {
            let emoji = reaction.emoji();
            let label = if agent_reply {
                fl!("chat-your-reaction", emoji = emoji)
            } else {
                fl!("chat-agent-reaction", emoji = emoji)
            };
            let fill = if agent_reply {
                self.theme.primary_wash()
            } else {
                self.theme.background
            };
            return Some(
                base.id(("chat-reaction", id))
                    .debug_selector(move || format!("chat-reaction-{id}"))
                    .when(
                        self.config.chat.layout != ChatLayoutMode::Terminal,
                        |badge| {
                            badge
                                .bg(rgb(fill))
                                .border_1()
                                .border_color(rgb(self.theme.active))
                        },
                    )
                    .aria_label(label.clone())
                    .tooltip(self.chat_hint(label))
                    .child(emoji),
            );
        }
        if !offered || !chat.can_react(entry.id) {
            return None;
        }
        let cursor = chat.session.since()?;
        let pane = chat.target.pane_id.clone();
        let reply = entry.id;
        let label = fl!("chat-react");
        let open = chat.next.reaction_picker == Some(cursor);
        let picker = open.then(|| self.reaction_picker(chat, reply, cursor, cx));
        Some(
            base.id(("chat-react", id))
                .debug_selector(move || format!("chat-react-{id}"))
                .role(Role::Button)
                .aria_label(label.clone())
                .when(!open, |button| button.tooltip(self.chat_hint(label)))
                .cursor_pointer()
                .bg(rgb(self.theme.background))
                .border_1()
                .border_color(rgb(self.theme.active))
                .when(open, |button| button.bg(rgb(self.theme.primary_wash())))
                .hover(|style| style.bg(rgb(self.theme.primary_wash())))
                .active(|style| style.opacity(0.65))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(chat) = this.chats.pane_mut(&pane)
                        && chat.can_react(reply)
                        && chat.session.since() == Some(cursor)
                    {
                        chat.next.reaction_picker = (!open).then_some(cursor);
                        cx.notify();
                    }
                }))
                .child(
                    svg()
                        .path("icons/more.svg")
                        .size(px(14.))
                        .text_color(rgb(if open {
                            self.theme.foreground
                        } else {
                            self.theme.subtext()
                        })),
                )
                .children(picker),
        )
    }

    pub(in crate::chat) fn close_reaction_picker(
        &mut self,
        pane: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chat) = self.chats.pane_mut(pane) else {
            return false;
        };
        if chat.next.reaction_picker.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    fn reaction_picker(
        &self,
        chat: &ChatPane,
        reply: EntryId,
        cursor: Cursor,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pane = chat.target.pane_id.clone();
        let rows = ReplyReaction::ALL.map(|reaction| {
            let (id, label) = match reaction {
                ReplyReaction::Proceed => ("chat-react-proceed", fl!("chat-agree")),
                ReplyReaction::Disagree => ("chat-react-disagree", fl!("chat-disagree")),
                ReplyReaction::Looking => ("chat-react-looking", fl!("chat-looking")),
            };
            let pane = pane.clone();
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(9.))
                .py(px(6.))
                .rounded(px(corners::SMALL))
                .cursor_pointer()
                .hover(|row| row.bg(rgb(self.theme.active)))
                .active(|row| row.opacity(0.7))
                .child(div().text_size(px(15.)).child(reaction.badge().emoji()))
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.react_to_reply(&pane, reply, cursor, reaction, cx);
                }))
        });
        let target = Bounds::new(Point::default(), size(px(30.), px(24.)));
        deferred(
            div().absolute().top_0().left_0().child(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .attach(target, Anchor::BottomLeft)
                    .offset(point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .occlude()
                            .p(px(4.))
                            .flex()
                            .flex_col()
                            .rounded(px(corners::CONTROL))
                            .border_1()
                            .border_color(rgb(self.theme.active))
                            .bg(rgb(self.theme.surface))
                            .shadow_md()
                            .text_size(self.chat_small_text())
                            .text_color(rgb(self.theme.foreground))
                            .children(rows)
                            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                                this.close_reaction_picker(&pane, cx);
                            })),
                    ),
            ),
        )
        .with_priority(1)
    }
}

/// Leave the bubble edges and the document heading to the enclosing row.
/// Keep the hover controls separate from the reaction's hit area.
pub(super) fn message(
    layout: ChatLayoutMode,
    side: Side,
    body: Div,
    copy: Div,
    tail: Option<TextLayout>,
    reaction: &mut Option<Stateful<Div>>,
) -> Div {
    use ChatLayoutMode::{Bubbles, Cards, Document, IA, IMessage, OpenCode, Terminal, Timeline};
    let plain = |body: Div, copy: Div| div().min_w_0().child(body).child(copy);
    let Some(badge) = reaction.take() else {
        return plain(body, copy);
    };
    match (layout, side) {
        (IMessage, _) | (Bubbles | Document | OpenCode, Side::User) => {
            *reaction = Some(badge);
            plain(body, copy)
        }
        (Cards | Terminal, _) => div()
            .flex()
            .items_start()
            .gap(px(8.))
            .min_w_0()
            .child(plain(body, copy).flex_1())
            .child(badge),
        (IA, _) => inline(body, copy, tail, badge),
        (Timeline, _) | (Bubbles | Document | OpenCode, Side::Agent) => {
            div().min_w_0().child(body).child(
                div()
                    .mt(px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.))
                    .when(layout == Document, |row| row.flex_row_reverse())
                    .child(badge)
                    .child(copy),
            )
        }
    }
}

/// Use the shaped end of the last paragraph, including wrapped lines.
/// When the badge doesn't fit or the message ends in a non-text block,
/// use the space next to Copy on the following line.
fn inline(body: Div, copy: Div, tail: Option<TextLayout>, badge: Stateful<Div>) -> Div {
    div()
        .min_w_0()
        .child(body)
        .child(div().mt(px(3.)).child(InlineFooter {
            badge: badge.into_any_element(),
            copy: copy.flex_none().into_any_element(),
            tail,
        }))
}

/// Reserve both hit areas in normal flex layout, including a second
/// line when needed. Only move the badge if it fits in the prose.
struct InlineFooter {
    badge: AnyElement,
    copy: AnyElement,
    tail: Option<TextLayout>,
}

impl Element for InlineFooter {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let badge = self.badge.request_layout(window, cx);
        let copy = self.copy.request_layout(window, cx);
        let style = Style {
            display: Display::Flex,
            flex_wrap: FlexWrap::Wrap,
            justify_content: Some(JustifyContent::SpaceBetween),
            align_items: Some(AlignItems::Center),
            ..Style::default()
        };
        (window.request_layout(style, [badge, copy], cx), badge)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        badge: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let slot = window.layout_bounds(*badge);
        let offset = self
            .tail
            .as_ref()
            .and_then(|text| {
                let end = text.position_for_index(text.len())?;
                let x = end.x + px(6.);
                let y = end.y + (text.line_height() - slot.size.height) * 0.5;
                (x + slot.size.width <= bounds.right()).then_some(point(x, y) - slot.origin)
            })
            .unwrap_or_default();
        window.with_element_offset(offset, |window| self.badge.prepaint(window, cx));
        self.copy.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.copy.paint(window, cx);
        self.badge.paint(window, cx);
    }
}
