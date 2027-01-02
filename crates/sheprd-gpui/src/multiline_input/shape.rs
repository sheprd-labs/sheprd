//! The shaped text of the field: its wrapped rows, where each is, and the
//! carets among them.

use super::CodeLook;
use crate::{caret::Carets, config::FontConfig};
use gpui::{Bounds, Pixels, TextRun, UnderlineStyle, Window, px, rgb};
use std::ops::Range;

/// One logical line's shaping: the wrapped rows, and the carets of the
/// unwrapped line for resolving where a byte offset or a click lands.
pub(super) struct LineShape {
    /// Byte range of the line in the whole text; no line holds the newline.
    pub(super) range: Range<usize>,
    pub(super) wrapped: gpui::WrappedLine,
    pub(super) carets: Carets,
    /// One entry per visual row, in painting order.
    pub(super) rows: Vec<RowShape>,
    /// The first row's top edge, from the top of the unscrolled text.
    pub(super) top: Pixels,
    /// Where the next line starts: past the rows, and the room under them.
    pub(super) bottom: Pixels,
}

impl LineShape {
    pub(super) fn len(&self) -> usize {
        self.range.end - self.range.start
    }
}

#[derive(Clone, Copy)]
pub(super) struct RowShape {
    /// Byte range of the visual row within the line's own text. A row starts
    /// at its wrap boundary glyph.
    pub(super) start: usize,
    pub(super) end: usize,
    /// Where the row's first glyph sits, in unwrapped coordinates.
    pub(super) start_x: f32,
    /// Where the row ends, in unwrapped coordinates: the next row's start,
    /// or the line's width.
    pub(super) end_x: f32,
}

impl RowShape {
    pub(super) fn width(&self) -> f32 {
        (self.end_x - self.start_x).max(0.)
    }
}

/// Where a byte offset of the text sits among the shaped rows.
#[derive(Clone, Copy)]
pub(super) struct CaretSpot {
    pub(super) line: usize,
    pub(super) row: usize,
    /// The caret's x in unwrapped coordinates of its line.
    pub(super) x: f32,
    /// The row's top edge, measured from the field's top, unscrolled.
    pub(super) y: Pixels,
}

/// The x of a row's left edge within the bounds: rows set against the
/// leading edge, which is the right one in RTL.
pub(super) fn row_left(bounds: Bounds<Pixels>, row: &RowShape, rtl: bool) -> Pixels {
    if rtl {
        bounds.right() - px(row.width())
    } else {
        bounds.left()
    }
}

/// The row a byte offset of the text lands on, and where in it.
pub(super) fn caret_position(
    lines: &[LineShape],
    line_height: Pixels,
    offset: usize,
) -> Option<CaretSpot> {
    let (line_index, line) = lines
        .iter()
        .enumerate()
        .find(|(_, line)| offset <= line.range.end)?;
    let local = offset.saturating_sub(line.range.start).min(line.len());
    let row = line
        .rows
        .iter()
        .position(|row| local < row.end)
        .unwrap_or(line.rows.len() - 1);
    Some(CaretSpot {
        line: line_index,
        row,
        x: f32::from(line.carets.x(local)),
        y: line.top + line_height * row as f32,
    })
}

/// Per visual row, its byte range within its line and its x extent in the
/// line's unwrapped coordinates.
fn row_table(wrapped: &gpui::WrappedLineLayout, len: usize) -> Vec<RowShape> {
    let boundaries = wrapped.wrap_boundaries();
    let mut rows = Vec::with_capacity(boundaries.len() + 1);
    let mut start = 0;
    let mut start_x = 0.0f32;
    for boundary in boundaries {
        let glyph = &wrapped.runs()[boundary.run_ix].glyphs[boundary.glyph_ix];
        let (byte, x) = (glyph.index, f32::from(glyph.position.x));
        rows.push(RowShape {
            start,
            end: byte,
            start_x,
            end_x: x,
        });
        start = byte;
        start_x = x;
    }
    rows.push(RowShape {
        start,
        end: len,
        start_x,
        end_x: f32::from(wrapped.unwrapped_layout.width),
    });
    rows
}

/// The underline for text the input method marked, over the whole text:
/// painting splits it across rows like any other glyph.
fn marked_runs(text: &str, marked: Range<usize>, base: &TextRun) -> Vec<TextRun> {
    let marked = marked.start.min(text.len())..marked.end.min(text.len());
    let underline = UnderlineStyle {
        color: Some(base.color),
        thickness: px(1.),
        wavy: false,
    };
    [
        TextRun {
            len: marked.start,
            ..base.clone()
        },
        TextRun {
            len: marked.end - marked.start,
            underline: Some(underline),
            ..base.clone()
        },
        TextRun {
            len: text.len() - marked.end,
            ..base.clone()
        },
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect()
}

/// Shape the whole text in `font`, wrapped at `wrap_width`; one entry per
/// logical line. Callers pass the field's own face, not the window's
/// default, so measured glyph widths match what the field draws.
pub(super) fn shape_lines(
    text: &str,
    text_color: u32,
    marked: Option<Range<usize>>,
    font: &FontConfig,
    wrap_width: Pixels,
    code: Option<&CodeLook>,
    window: &Window,
) -> Option<Vec<LineShape>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let base = TextRun {
        len: text.len(),
        font: font.font(),
        color: rgb(text_color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = match (code, marked) {
        (Some(code), marked) => code.runs(text, marked, &base),
        (None, Some(marked)) => marked_runs(text, marked, &base),
        (None, None) => vec![base],
    };
    let wrapped =
        window
            .text_system()
            .shape_text(text.into(), px(font.size), &runs, Some(wrap_width), None);
    let Ok(wrapped) = wrapped else {
        tracing::warn!("the chat composer's text failed to shape");
        return None;
    };
    let mut lines = Vec::new();
    // The runs cover the whole text; a newline splits logical lines but
    // belongs to none of them, so byte offsets still run through it.
    let mut base = 0usize;
    let mut top = px(0.);
    for wrapped in wrapped {
        let len = wrapped.len();
        let range = base..base + len;
        let line_text = &text[range.clone()];
        let carets = Carets::new(line_text, &wrapped.unwrapped_layout);
        let rows = row_table(&wrapped, len);
        let room = code.map_or(0., |code| code.room_under(lines.len()));
        let bottom = top + px(font.line_height() * rows.len() as f32 + room);
        lines.push(LineShape {
            range,
            wrapped,
            carets,
            rows,
            top,
            bottom,
        });
        top = bottom;
        base += len + 1; // + the newline that split the lines
    }
    Some(lines)
}

/// How many visual rows the text wraps to at `wrap_width`, for sizing the
/// canvas before its laid-out bounds come back.
pub(crate) fn visual_rows(
    text: &str,
    font: gpui::Font,
    font_size: f32,
    wrap_width: Pixels,
    window: &Window,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(0xffffff).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    match window.text_system().shape_text(
        text.into(),
        px(font_size),
        &[run],
        Some(wrap_width),
        None,
    ) {
        Ok(lines) => lines
            .iter()
            .map(|line| line.wrap_boundaries().len() + 1)
            .sum(),
        Err(_) => 1,
    }
}

/// How tall the shaped text is, unscrolled.
pub(super) fn total_height(lines: &[LineShape]) -> Pixels {
    lines.last().map_or(px(0.), |line| line.bottom)
}

/// The whole visual rows of shaped text.
pub(super) fn rows_total(lines: &[LineShape]) -> usize {
    lines.iter().map(|line| line.rows.len()).sum()
}

/// Byte range of the logical line holding `offset`.
pub(super) fn line_range(text: &str, offset: usize) -> Range<usize> {
    let start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index);
    start..end
}
