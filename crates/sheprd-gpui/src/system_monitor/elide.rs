//! Names, paths and commands cut to their room in the MIDDLE, keeping
//! their end ("…/bin/cargo"), with the whole text a hover away. Numbers
//! and units are never cut: they are sized to fit instead.
// i18n: migrated

use crate::devices_overview::Look;
use gpui::{prelude::*, *};

/// The width of one character of the monitor's terminal face, a share of
/// its size; the faces Sheprd ships are 0.6 em wide.
pub(crate) fn mono_char(look: &Look) -> f32 {
    (look.mono.size - 1.) * 0.6
}

/// `text` in `room` characters with its middle left out, or None when it
/// fits. A third of the room keeps the start, the rest the end.
pub(crate) fn middle(text: &str, room: usize) -> Option<String> {
    let count = text.chars().count();
    if count <= room {
        return None;
    }
    if room <= 1 {
        return Some("…".to_owned()); // i18n: data
    }
    let keep = room - 1;
    let head = keep / 3;
    let tail = keep - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    Some(format!("{start}…{end}")) // i18n: data
}

#[cfg(test)]
thread_local! {
    /// Every text cut while drawing, whole, for tests of what is cut.
    pub(crate) static CUT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `text` in the terminal face in `room` characters: whole when it fits,
/// else cut in the middle with the whole text as its tooltip. `id` names
/// the element the tooltip hangs on.
pub(crate) fn mono(look: &Look, text: &str, room: usize, id: ElementId) -> AnyElement {
    match middle(text, room) {
        None => look.mono(text.to_owned()).into_any_element(),
        Some(short) => {
            #[cfg(test)]
            CUT.with(|cut| cut.borrow_mut().push(text.to_owned()));
            let whole = SharedString::from(text.to_owned());
            let (foreground, surface) = (look.theme.foreground, look.theme.surface);
            look.mono(short)
                .id(id)
                .debug_selector(|| "system-monitor-cut".to_owned()) // i18n: data
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::usage::Hint {
                        text: whole.clone(),
                        foreground,
                        surface,
                    })
                    .into()
                })
                .into_any_element()
        }
    }
}
