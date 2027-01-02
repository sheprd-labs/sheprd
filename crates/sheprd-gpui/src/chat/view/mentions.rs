//! The files an `@` in the draft lists, over the composer as the `/` list is.
// i18n: migrated

use super::shortcuts::CompletionFrame;
use crate::{
    SheprdWindow,
    chat::{chats::ChatPane, mentions::Shown},
    code_search::Hit,
    config::{corners, mix},
    i18n::fl,
};
use gpui::{prelude::*, *};
use std::ops::Range;

/// `path` as its name and the folder it is in, a folder's name with its `/`.
pub(in crate::chat) fn split_name(path: &str) -> (&str, &str) {
    let at = path
        .trim_end_matches('/')
        .rfind('/')
        .map_or(0, |slash| slash + 1);
    (&path[at..], &path[..at])
}

/// The parts of `ranges` inside `part`, relative to its start.
pub(in crate::chat) fn within(ranges: &[Range<usize>], part: Range<usize>) -> Vec<Range<usize>> {
    ranges
        .iter()
        .map(|range| range.start.max(part.start)..range.end.min(part.end))
        .filter(|range| range.start < range.end)
        .map(|range| range.start - part.start..range.end - part.start)
        .collect()
}

impl SheprdWindow {
    pub(super) fn render_chat_mentions(
        &self,
        chat: &ChatPane,
        below: bool,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = chat.shown_mentions(cx)?;
        let theme = &self.theme;
        let small = self.chat_small_text();
        let note = |selector: &'static str, text: String| {
            div()
                .debug_selector(move || selector.into())
                .px(px(12.))
                .py(px(10.))
                .text_size(small)
                .text_color(rgb(theme.subtext()))
                .child(text)
        };
        let frame = CompletionFrame::new(chat, below, height, cx);
        let (files, hits) = match shown {
            Shown::Reading => {
                let note = note("chat-files-reading", fl!("chat-files-reading"));
                return Some(frame.render("chat-files", theme, |panel| panel.child(note)));
            }
            Shown::Unavailable => {
                let note = note("chat-files-unavailable", fl!("chat-files-unavailable"));
                return Some(frame.render("chat-files", theme, |panel| panel.child(note)));
            }
            Shown::Files { files, hits } => (files, hits),
        };
        let selected = chat.mentions.selected.min(hits.len().saturating_sub(1));
        let rows: Vec<AnyElement> = hits
            .iter()
            .enumerate()
            .filter_map(|(row, hit)| {
                let path = files.get(hit.item)?;
                Some(self.chat_mention_row(chat, path, hit, row, row == selected, cx))
            })
            .collect();
        let insert = if chat.long_form.open {
            fl!("chat-shortcuts-palette-action-tab-insert")
        } else {
            fl!("chat-shortcuts-palette-action-insert")
        };
        let into = hits
            .get(selected)
            .and_then(|hit| files.get(hit.item))
            .is_some_and(|path| path.ends_with('/'));
        let footer = div()
            .debug_selector(|| "chat-files-footer".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(5.))
            .border_t_1()
            .border_color(rgb(theme.active))
            .bg(rgb(mix(theme.surface, theme.background, 40)))
            .text_size((small - px(1.)).max(px(10.)))
            .text_color(rgb(theme.muted))
            .child(fl!("chat-shortcuts-palette-hint-navigate"))
            .child(insert)
            .when(into, |footer| footer.child(fl!("chat-files-open-folder")));
        let list = div()
            .id("chat-files-rows")
            .debug_selector(|| "chat-files-rows".into())
            .role(Role::ListBox)
            .aria_label(fl!("chat-files-heading"))
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(4.))
            .overflow_y_scroll()
            .track_scroll(&chat.mentions.scroll)
            .children(rows);
        Some(frame.render("chat-files", theme, |panel| panel.child(list).child(footer)))
    }

    fn chat_mention_row(
        &self,
        chat: &ChatPane,
        path: &str,
        hit: &Hit,
        row: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = &self.theme;
        let (name, folder) = split_name(path);
        let matched = HighlightStyle {
            color: Some(rgb(theme.primary()).into()),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let styled = |text: &str, part: Range<usize>| {
            StyledText::new(text.to_owned()).with_highlights(
                within(&hit.highlights, part)
                    .into_iter()
                    .map(|range| (range, matched)),
            )
        };
        let icon = if path.ends_with('/') {
            "icons/chevron-right.svg"
        } else {
            "icons/file.svg"
        };
        let pane_id = chat.target.pane_id.clone();
        div()
            .id(("chat-file", row))
            .debug_selector(move || format!("chat-file-{row}"))
            .role(Role::ListBoxOption)
            .aria_label(path.to_owned())
            .aria_selected(selected)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(corners::SMALL))
            .cursor_pointer()
            .text_size(self.chat_small_text())
            .when(selected, |row| row.bg(rgb(theme.active)))
            .hover(|row| row.bg(rgb(theme.active)))
            .child(
                svg()
                    .flex_none()
                    .path(icon)
                    .size(px(12.))
                    .text_color(rgb(theme.subtext())),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.7))
                    .truncate()
                    .text_color(rgb(theme.foreground))
                    .child(styled(name, folder.len()..path.len())),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme.subtext()))
                    .child(styled(folder, 0..folder.len())),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.pick_chat_mention(&pane_id, row, false, cx);
            }))
            .into_any_element()
    }
}
