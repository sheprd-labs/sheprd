#![allow(clippy::unwrap_used)]

//! The candidate window's place when the platform asks mid-composition,
//! right after the marked text arrives and before the next frame relaid
//! the field. The compose and the query share one update so the field's
//! laid-out lines are still the previous frame's, as on the platform.

use super::*;
use gpui::EntityInputHandler;

/// Composes `text` and asks for the candidate window's place over
/// UTF-16 `range` before the next frame relays the field.
fn mid_composition(
    input: &Entity<MultilineInput>,
    text: &str,
    selection: Range<usize>,
    range: Range<usize>,
    cx: &mut VisualTestContext,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, text, Some(selection), window, cx);
            let place = input
                .bounds_for_range(range, Bounds::default(), window, cx)
                .unwrap();
            (place, input.bounds.unwrap())
        })
    })
}

#[gpui::test]
fn an_empty_field_puts_the_candidate_window_where_the_caret_waits(
    cx: &mut TestAppContext,
) {
    let (input, cx) = field(cx);
    let (place, bounds) = cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            let place = input
                .bounds_for_range(0..0, Bounds::default(), window, cx)
                .unwrap();
            (place, input.bounds.unwrap())
        })
    });
    assert!(
        place.left() >= bounds.left() && place.right() <= bounds.right(),
        "{place:?} in {bounds:?}"
    );
    assert_eq!(place.top(), bounds.top());
}

#[gpui::test]
fn an_empty_field_keeps_the_caret_at_the_top_after_a_scrolled_text_is_deleted(
    cx: &mut TestAppContext,
) {
    // Select-all-and-delete of a long scrolled message: did_edit leaves the
    // previous scroll unchanged until the next paint relays the field, so the
    // empty field's caret rect must not subtract that stale scroll; the empty
    // caret waits at the field's top.
    let (input, cx) = field(cx);
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, &"a".repeat(1_200), window, cx);
        })
    });
    draw(cx);
    let scroll = input.read_with(cx, |input, _| input.scroll);
    assert!(scroll > px(0.), "the long text did not scroll: {scroll:?}");
    // Select all and delete, as the platform's select-all-then-backspace does.
    let len = input.read_with(cx, |input, _| input.text().len());
    // Delete and query share one update: the harness repaints between
    // updates, and a repaint of the empty field clamps the scroll back to
    // zero, which would hide the stale scroll this fix covers.
    let (place, bounds) = cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(Some(0..len), "", window, cx);
            assert!(
                input.scroll > px(0.),
                "the delete cleared the scroll early: {:?}",
                input.scroll
            );
            let place = input
                .bounds_for_range(0..0, Bounds::default(), window, cx)
                .unwrap();
            (place, input.bounds.unwrap())
        })
    });
    assert_eq!(place.top(), bounds.top());
    assert_eq!(place.bottom(), bounds.bottom());
}

#[gpui::test]
fn composition_below_a_full_field_keeps_the_candidate_window_on_the_field(
    cx: &mut TestAppContext,
) {
    // The scroll stays from the previous frame until the next paint reveals
    // the caret, so composition wrapping past a full field's bottom must not
    // send the candidate window below the field.
    let (input, cx) = field(cx);
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, &"a".repeat(1_200), window, cx);
        })
    });
    draw(cx);
    let scroll = input.read_with(cx, |input, _| input.scroll);
    assert!(scroll > px(0.), "the long text did not scroll: {scroll:?}");
    let len = input.read_with(cx, |input, _| input.text().len());
    let (place, bounds) = cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(Some(len..len), "a", Some(len + 1..len + 1), window, cx);
            let place = input
                .bounds_for_range(0..len + 1, Bounds::default(), window, cx)
                .unwrap();
            (place, input.bounds.unwrap())
        })
    });
    assert!(
        place.top() >= bounds.top() && place.bottom() <= bounds.bottom(),
        "{place:?} in {bounds:?}"
    );
}

#[gpui::test]
fn the_candidate_window_stays_on_the_field_when_the_platform_asks_mid_composition(
    cx: &mut TestAppContext,
) {
    // macOS asks for the candidate window's place right after setMarkedText,
    // before the next frame relaid the field, so the laid-out lines are gone
    // or too short for the new offsets; the answer must still be a real
    // rectangle on the field rather than nothing, which the platform reads
    // as the screen's origin.
    let (input, cx) = field(cx);
    let (place, bounds) = mid_composition(&input, "s", 1..1, 0..1, cx);
    assert!(
        place.left() >= bounds.left() && place.right() <= bounds.right(),
        "{place:?} in {bounds:?}"
    );
    assert!(place.right() > place.left());
    assert!(place.top() >= bounds.top() - px(1.));
}

#[gpui::test]
fn composing_past_the_last_drawn_text_keeps_the_candidates_on_the_field(
    cx: &mut TestAppContext,
) {
    // The laid-out lines cover the drawn text only; a composition extending
    // past its end must still land on the field, not on nothing.
    let (input, cx) = field(cx);
    cx.simulate_input("ab");
    draw(cx);
    let (place, bounds) = mid_composition(&input, "s", 3..3, 2..3, cx);
    assert!(
        place.left() >= bounds.left() && place.right() <= bounds.right(),
        "{place:?} in {bounds:?}"
    );
    assert!(place.right() > place.left());
    assert!(place.top() >= bounds.top() - px(1.));
}