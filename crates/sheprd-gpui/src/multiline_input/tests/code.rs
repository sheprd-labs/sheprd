#![allow(clippy::unwrap_used)]

//! The field as an editor of source.

use super::*;
use std::collections::BTreeMap;

const TEXT: &str = "one\ntwo\nthree";

fn source(
    look: CodeLook,
    cx: &mut TestAppContext,
) -> (Entity<MultilineInput>, &mut VisualTestContext) {
    let (input, cx) = field(cx);
    input.update(cx, |input, cx| {
        input.set_fill(true, cx);
        input.set_text_quiet(TEXT, cx);
        input.reset_history(true);
        input.set_code(look, cx);
    });
    draw(cx);
    draw(cx);
    (input, cx)
}

#[gpui::test]
fn room_under_a_line_moves_the_ones_below_and_clicks_follow(cx: &mut TestAppContext) {
    let look = CodeLook {
        rooms: BTreeMap::from([(0, 40.)]),
        ..CodeLook::default()
    };
    let (input, cx) = source(look, cx);
    input.read_with(cx, |input, _| {
        let height = px(input.line_height());
        assert_eq!(input.room_top(0), Some(height));
        assert_eq!(input.room_top(1), Some(height * 2. + px(40.)));
        assert_eq!(input.room_top(9), None);
        // Every line is where a click on it lands.
        for at in [0, 4, 8] {
            assert_eq!(input.index_for_point(input.point_of(at)), Some(at));
        }
        // A click in the room is on the line above it.
        let bounds = input.bounds.unwrap();
        let room = bounds.origin + point(px(0.), height + px(20.));
        assert_eq!(input.index_for_point(room), Some(0));
    });
}

#[gpui::test]
fn enter_is_a_new_line_and_undo_takes_it_back(cx: &mut TestAppContext) {
    let (input, cx) = source(CodeLook::default(), cx);
    input.update(cx, |input, cx| input.show_range(3..3, cx));
    cx.simulate_keystrokes("enter");
    input.read_with(cx, |input, _| assert_eq!(input.text(), "one\n\ntwo\nthree"));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    input.read_with(cx, |input, _| assert_eq!(input.text(), TEXT));
}

#[gpui::test]
fn hidden_text_is_not_drawn_or_spoken(cx: &mut TestAppContext) {
    let look = CodeLook {
        inks: vec![(0..3, Ink::Color(0xff0000)), (4..7, Ink::Hidden)],
        ..CodeLook::default()
    };
    let (input, cx) = source(look.clone(), cx);
    input.read_with(cx, |input, _| {
        assert_eq!(input.spoken_text().as_ref(), "one\n•••\nthree");
    });
    let base = TextRun {
        len: 0,
        font: Config::default().ui.font(),
        color: rgb(0xffffff).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = look.runs(TEXT, None, &base);
    assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), TEXT.len());
    assert_eq!(
        runs.iter().map(|run| run.len).collect::<Vec<_>>(),
        [3, 1, 3, 6]
    );
    assert_eq!(runs[2].color.a, 0.);
}

/// What a screen reader gets of `TEXT`, its second line hidden, once `edit`
/// changed it and before the owner hears of it.
fn spoken_after(
    cx: &mut TestAppContext,
    edit: impl FnOnce(&mut MultilineInput, &mut Context<MultilineInput>),
) -> String {
    let look = CodeLook {
        inks: vec![(0..3, Ink::Color(0xff0000)), (4..7, Ink::Hidden)],
        ..CodeLook::default()
    };
    let (input, cx) = source(look, cx);
    input.update(cx, |input, cx| {
        edit(input, cx);
        input.spoken_text().to_string()
    })
}

#[gpui::test]
fn what_is_hidden_stays_so_through_edits_around_it(cx: &mut TestAppContext) {
    let paste = |range: Range<usize>, text: &'static str| {
        move |input: &mut MultilineInput, cx: &mut Context<MultilineInput>| {
            input.show_range(range, cx);
            input.paste(text, cx);
        }
    };
    for (range, text, spoken) in [
        // Before it, longer and shorter, and after it.
        (0..0, "é and ", "é and one\n•••\nthree"),
        (0..3, "", "\n•••\nthree"),
        (13..13, "!", "one\n•••\nthree!"),
        // In it, and at both its ends.
        (5..5, "secret", "one\n•••\nthree"),
        (4..4, "x", "one\n•••\nthree"),
        (7..7, "x", "one\n•••\nthree"),
        // Over its edges, which leaves a part of it.
        (2..5, "", "on•••\nthree"),
        (6..9, "", "one\n•••hree"),
        // All of it.
        (3..7, "", "one\nthree"),
    ] {
        assert_eq!(
            spoken_after(cx, paste(range.clone(), text)),
            spoken,
            "{range:?} {text:?}"
        );
    }
}

#[gpui::test]
fn what_is_hidden_stays_so_through_undo_and_redo(cx: &mut TestAppContext) {
    let spoken = spoken_after(cx, |input, cx| {
        input.show_range(0..3, cx);
        input.paste("", cx);
        input.restore(false, &mut Vec::new(), cx);
        assert_eq!(input.text(), TEXT);
        assert_eq!(input.spoken_text().as_ref(), "one\n•••\nthree");
        input.restore(true, &mut Vec::new(), cx);
    });
    assert_eq!(spoken, "\n•••\nthree");
}

#[test]
fn hidden_stretches_that_do_not_fit_grow_and_colours_go() {
    let mut look = CodeLook {
        inks: vec![
            (0..2, Ink::Color(1)),
            (2..4, Ink::Hidden),
            (4..6, Ink::Color(1)),
            (5..99, Ink::Hidden),
        ],
        ..CodeLook::default()
    };
    // Both ends of the first are inside a character.
    look.fit("aéébcd");
    assert_eq!(look.inks, [(1..5, Ink::Hidden), (5..8, Ink::Hidden)]);
}

#[gpui::test]
fn the_last_line_wrapping_tells_observers(cx: &mut TestAppContext) {
    let (input, cx) = source(CodeLook::default(), cx);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _watch = cx.update(|_, cx| {
        let seen = seen.clone();
        cx.observe(&input, move |input, cx| {
            seen.borrow_mut().push(input.read(cx).room_top(2));
        })
    });
    input.update(cx, |input, cx| {
        input.show_range(TEXT.len()..TEXT.len(), cx);
        input.paste(&" word".repeat(60), cx);
    });
    draw(cx);
    let top = input.read_with(cx, |input, _| input.room_top(2));
    assert!(top > Some(px(input.read_with(cx, |input, _| input.line_height()) * 3.)));
    assert_eq!(seen.borrow().last(), Some(&top));
}
