//! The platform text input boundary and the focus handle for the field.

use std::ops::Range;

use gpui::{
    App, Bounds, Context, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Pixels, Point,
    UTF16Selection, Window, point, px,
};

use super::{CaretSpot, Changed, MultilineInput, caret_position, row_left, shape_lines};
use crate::text_editing::{Newlines, byte_range, to_utf16};

impl EventEmitter<Changed> for MultilineInput {}

impl Focusable for MultilineInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for MultilineInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = byte_range(self.text(), range);
        *actual = Some(to_utf16(self.text(), range.start)..to_utf16(self.text(), range.end));
        Some(self.edit.text[range].into())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.edit.selection();
        Some(UTF16Selection {
            range: to_utf16(self.text(), selection.start)..to_utf16(self.text(), selection.end),
            reversed: self.edit.cursor < self.edit.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.edit
            .marked
            .as_ref()
            .map(|r| to_utf16(self.text(), r.start)..to_utf16(self.text(), r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.edit.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.edit.replace(range, text, false, None, Newlines::Keep);
        self.did_edit(changed, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self
            .edit
            .replace(range, text, true, selection, Newlines::Keep);
        self.did_edit(changed, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds?;
        let line_height = px(self.font.line_height());
        let range = byte_range(self.text(), range);
        // An empty field's caret waits where text starts; the input
        // method's box is there. A previous long text may have left a
        // scroll behind until the next paint; the empty caret belongs at
        // the field's top, not above it by that stale scroll.
        if self.text().is_empty() {
            let x = match crate::direction::is_rtl() {
                false => bounds.left(),
                true => (bounds.right() - px(1.)).max(bounds.left()),
            };
            return Some(Bounds::from_corners(
                point(x, bounds.top()),
                point(x, bounds.bottom()),
            ));
        }
        // The platform can ask mid-composition, right after the marked
        // text arrived and before the next frame relaid the field: the
        // laid-out lines may be gone, or too short for the new offsets.
        // Shape the display text now instead of answering nothing, which
        // the platform reads as the screen's origin and opens the
        // candidate window there.
        let covers = |lines: &Vec<crate::multiline_input::LineShape>| {
            caret_position(lines, line_height, range.start).is_some()
                && caret_position(lines, line_height, range.end).is_some()
        };
        let shaped;
        let lines = match self.lines.as_ref().filter(|lines| covers(lines)) {
            Some(lines) => lines.as_slice(),
            None => {
                shaped = shape_lines(
                    &self.edit.text,
                    self.theme.foreground,
                    self.edit.marked.clone(),
                    &self.font,
                    bounds.size.width,
                    window,
                )?;
                shaped.as_slice()
            }
        };
        let start = caret_position(lines, line_height, range.start)?;
        let end = caret_position(lines, line_height, range.end)?;
        let abs_x = |spot: CaretSpot| {
            let line = &lines[spot.line];
            let row = &line.rows[spot.row];
            row_left(bounds, row) + px(spot.x - row.start_x)
        };
        let line_height_f = self.font.line_height();
        // The scroll stays from the previous frame until the next paint
        // reveals the caret, so composition wrapping past a full field's
        // bottom would place the caret row outside the field. Clamp the
        // rectangle into the field so the candidate window stays on it.
        let top = |spot: CaretSpot| {
            (bounds.top() + spot.y - self.scroll).clamp(bounds.top(), bounds.bottom())
        };
        let bottom = |spot: CaretSpot| {
            let top = top(spot);
            (top + px(line_height_f)).clamp(top, bounds.bottom())
        };
        if start.line == end.line && start.row == end.row {
            return Some(Bounds::from_corners(
                point(abs_x(start), top(start)),
                point(abs_x(end), bottom(start)),
            ));
        }
        // A range across rows: box the whole thing; an input method's
        // candidate window is happy with a box.
        Some(Bounds::from_corners(
            point(bounds.left(), top(start)),
            point(bounds.right(), bottom(end)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.bounds?;
        if position.y < bounds.top() || position.y > bounds.bottom() {
            return None;
        }
        Some(to_utf16(self.text(), self.index_for_point(position)?))
    }
}
