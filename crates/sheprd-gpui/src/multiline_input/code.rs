//! The field as an editor of a file's source: coloured, its lines numbered
//! and tinted, parts of it hidden, and with room under lines for what the
//! owner has to say there.

use super::{LineShape, MultilineInput, shape::row_left};
use crate::config::corners;
use gpui::{
    App, Bounds, ContentMask, Context, Div, KeyDownEvent, Pixels, SharedString, Stateful,
    TextAlign, TextRun, UnderlineStyle, Window, fill, point, prelude::*, px, rgb, size,
};
use std::{collections::BTreeMap, ops::Range};

/// The columns the line numbers take, with the space on both sides.
const GUTTER: Pixels = px(44.);
const GUTTER_GAP: Pixels = px(12.);

/// How a stretch of the source is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    Color(u32),
    /// Covered: takes its room, and shows nothing of what it says.
    Hidden,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CodeLook {
    /// Stretches drawn unlike plain text, in order and apart.
    pub(crate) inks: Vec<(Range<usize>, Ink)>,
    /// What to fill behind a line, counted from 0.
    pub(crate) tints: BTreeMap<usize, u32>,
    /// The room to leave under a line.
    pub(crate) rooms: BTreeMap<usize, f32>,
}

impl CodeLook {
    pub(super) fn gutter(&self) -> Pixels {
        GUTTER
    }

    pub(super) fn room_under(&self, line: usize) -> f32 {
        self.rooms.get(&line).copied().unwrap_or_default()
    }

    /// The inks that still fit `text`. The owner works them out apart from
    /// typing, so they can be a moment older than the text.
    fn fitting<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (Range<usize>, Ink)> + 'a {
        self.inks
            .iter()
            .filter(|(range, _)| text.get(range.clone()).is_some())
            .cloned()
    }

    pub(super) fn runs(
        &self,
        text: &str,
        marked: Option<Range<usize>>,
        base: &TextRun,
    ) -> Vec<TextRun> {
        let marked = marked.unwrap_or(0..0);
        let mut cuts = vec![0, text.len()];
        cuts.extend([marked.start.min(text.len()), marked.end.min(text.len())]);
        let inks: Vec<_> = self.fitting(text).collect();
        cuts.extend(inks.iter().flat_map(|(range, _)| [range.start, range.end]));
        cuts.sort_unstable();
        cuts.dedup();
        let mut inks = inks.into_iter().peekable();
        cuts.windows(2)
            .map(|cut| {
                while inks.next_if(|(range, _)| range.end <= cut[0]).is_some() {}
                let color = match inks.peek() {
                    Some((range, ink)) if range.start <= cut[0] => match ink {
                        Ink::Color(color) => rgb(*color).into(),
                        Ink::Hidden => gpui::transparent_black(),
                    },
                    _ => base.color,
                };
                TextRun {
                    len: cut[1] - cut[0],
                    color,
                    underline: marked.contains(&cut[0]).then_some(UnderlineStyle {
                        color: Some(base.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..base.clone()
                }
            })
            .collect()
    }
}

impl MultilineInput {
    /// Shows the text as source. Unchanged is a no-op.
    pub(crate) fn set_code(&mut self, look: CodeLook, cx: &mut Context<Self>) {
        if self.code.as_deref() != Some(&look) {
            self.code = Some(Box::new(look));
            self.lines_stale = true;
            cx.notify();
        }
    }

    /// Selects `range` and scrolls it into view.
    pub(crate) fn show_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if self.is_composing() || self.edit.text.get(range.clone()).is_none() {
            return;
        }
        self.break_typing();
        (self.edit.anchor, self.edit.cursor) = (range.start, range.end);
        self.goal_x = None;
        self.reveal_caret = true;
        cx.notify();
    }

    /// Where the room under `line` starts, from the top of the field as it is
    /// scrolled, as of the last paint. Observers hear when it moves.
    pub(crate) fn room_top(&self, line: usize) -> Option<Pixels> {
        let shape = self.lines.as_ref()?.get(line)?;
        let rows = px(self.font.line_height() * shape.rows.len() as f32);
        Some(shape.top + rows - self.scroll)
    }

    /// The width the text has, as of the last paint.
    pub(crate) fn text_width(&self) -> Option<Pixels> {
        self.wrap_width
    }

    /// The text for a screen reader, without what is hidden.
    pub(super) fn spoken_text(&self) -> SharedString {
        let mut text = self.edit.text.clone();
        if let Some(code) = &self.code {
            let hidden: Vec<_> = code
                .fitting(&self.edit.text)
                .filter(|(_, ink)| *ink == Ink::Hidden)
                .collect();
            for (range, _) in hidden.into_iter().rev() {
                text.replace_range(range, "•••");
            }
        }
        text.into()
    }

    /// Undo and redo of the source, which has no owner's files to step with.
    pub(super) fn code_history(
        &self,
        field: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.code.is_none() {
            return field;
        }
        field
            .on_action(cx.listener(|this, _: &crate::actions::Undo, _, cx| {
                this.restore(false, &mut Vec::new(), cx);
            }))
            .on_action(cx.listener(|this, _: &crate::actions::Redo, _, cx| {
                this.restore(true, &mut Vec::new(), cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if crate::actions::history_key(&event.keystroke) && !this.is_composing() {
                    this.restore(event.keystroke.modifiers.shift, &mut Vec::new(), cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
    }

    /// Tells observers that lines moved, for what they draw in the room under
    /// them. Called in paint, once the scroll is settled and before `shape`
    /// replaces the last one.
    pub(super) fn report_layout(
        &mut self,
        shape: &[LineShape],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.code.is_none() {
            return;
        }
        let same = self.lines.as_ref().is_some_and(|old| {
            old.len() == shape.len() && old.iter().zip(shape).all(|(old, new)| old.top == new.top)
        }) && self.laid_scroll == Some(self.scroll);
        if !same {
            self.laid_scroll = Some(self.scroll);
            // GPUI suppresses frame requests made during paint.
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
    }

    /// Everything of the code look but the text itself, under it.
    pub(super) fn paint_code(
        &self,
        shape: &[LineShape],
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(code) = &self.code else { return };
        let line_height = px(self.font.line_height());
        let whole = Bounds::from_corners(
            point(bounds.left() - code.gutter(), bounds.top()),
            bounds.bottom_right(),
        );
        let caret_line = self.edit.text[..self.edit.cursor].matches('\n').count();
        window.with_content_mask(Some(ContentMask { bounds: whole }), |window| {
            for (index, line) in shape.iter().enumerate() {
                let top = bounds.top() + line.top - self.scroll;
                let rows = line_height * line.rows.len() as f32;
                if top > bounds.bottom() || top + rows < bounds.top() {
                    continue;
                }
                if let Some(tint) = code.tints.get(&index) {
                    window.paint_quad(fill(
                        Bounds::new(point(whole.left(), top), size(whole.size.width, rows)),
                        rgb(*tint),
                    ));
                }
                let number = (index + 1).to_string();
                let run = TextRun {
                    len: number.len(),
                    font: self.font.font(),
                    color: rgb(if index == caret_line {
                        self.theme.foreground
                    } else {
                        self.theme.muted
                    })
                    .into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let number = window.text_system().shape_line(
                    number.into(),
                    px(self.font.size),
                    &[run],
                    None,
                );
                let at = point(bounds.left() - GUTTER_GAP - number.width, top);
                let _ = number.paint(at, line_height, TextAlign::Left, None, window, cx);
            }
            let cover = rgb(self.theme.active);
            for (range, ink) in code.fitting(&self.edit.text) {
                if ink == Ink::Hidden {
                    self.paint_cover(range, cover, shape, bounds, window);
                }
            }
        });
    }

    /// Covers a hidden stretch, a little inside its rows so that two lines'
    /// covers stay apart.
    fn paint_cover(
        &self,
        range: Range<usize>,
        cover: gpui::Rgba,
        shape: &[LineShape],
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) {
        let line_height = px(self.font.line_height());
        for line in shape {
            if range.end <= line.range.start || range.start >= line.range.end {
                continue;
            }
            let from = range.start.max(line.range.start) - line.range.start;
            let to = range.end.min(line.range.end) - line.range.start;
            for (index, row) in line.rows.iter().enumerate() {
                let (from, to) = (from.max(row.start), to.min(row.end));
                if from >= to {
                    continue;
                }
                let origin = row_left(bounds, row, self.is_rtl()) - px(row.start_x);
                let top = bounds.top() + line.top + line_height * index as f32 - self.scroll;
                window.paint_quad(
                    fill(
                        Bounds::from_corners(
                            point(origin + line.carets.x(from), top + px(2.)),
                            point(origin + line.carets.x(to), top + line_height - px(2.)),
                        ),
                        cover,
                    )
                    .corner_radii(px(corners::SMALL)),
                );
            }
        }
    }
}
