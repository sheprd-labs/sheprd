//! The parts of a row: its text, its tooltip and its check mark.

use super::{Checks, Lifecycle, Row};
use crate::{
    SheprdWindow,
    config::Theme,
    i18n::fl,
    orchestrator::{CheckState, DetailTab, check_slot},
    sidebar::label_text,
    space_origin::OriginTarget,
};
use gpui::{prelude::*, *};

fn slot_color(theme: &Theme, slot: usize) -> u32 {
    theme.ink(theme.palette[slot])
}

fn lifecycle_word(lifecycle: Lifecycle) -> String {
    match lifecycle {
        Lifecycle::Closed => fl!("orchestrator-standing-closed"),
        Lifecycle::Draft => fl!("orchestrator-badge-draft"),
        Lifecycle::Merged => fl!("orchestrator-standing-merged"),
    }
}

/// The icon, color and words of a row's checks.
fn checks_mark(checks: Checks, theme: &Theme) -> (&'static str, u32, String) {
    let color = check_slot(checks.state).map_or(theme.muted, |slot| slot_color(theme, slot));
    let (icon, words) = match checks.state {
        CheckState::Failed => (
            "icons/error.svg",
            fl!(
                "orchestrator-checks-failing",
                failing = checks.failed,
                total = checks.total
            ),
        ),
        CheckState::Pending => ("icons/refresh.svg", fl!("orchestrator-checks-running")),
        CheckState::Passed | CheckState::Skipped => {
            ("icons/check.svg", fl!("orchestrator-checks-passed"))
        }
    };
    (icon, color, words)
}

/// What a screen reader says for the check mark: what its click does, and
/// the checks' result.
pub(super) fn checks_label(number: u64, checks: Checks, theme: &Theme) -> String {
    let (_, _, words) = checks_mark(checks, theme);
    fl!(
        "sidebar-pull-request-checks",
        number = number,
        state = words
    )
}

impl Row {
    /// What a screen reader says for the row.
    pub(in crate::pull_request) fn spoken(&self) -> String {
        let name = self.full();
        match self.lifecycle.map(lifecycle_word) {
            Some(state) => fl!("sidebar-pull-request-spoken", name = name, state = state),
            None => fl!("sidebar-pull-request-spoken-plain", name = name),
        }
    }
}

/// The text of the row `key`: the repository's name and the number, then the
/// title, on one line. The title takes the width that is left and is cut
/// first; only a name longer than the row, with no title left to cut, is cut
/// too. The number never is. The title's box stays with no title, so what
/// follows it keeps to the end of the row. The number, which `page` names,
/// has its own click: the page on GitHub.
pub(in crate::pull_request) fn text(
    row: &Row,
    key: &str,
    page: String,
    reference: u32,
    title: u32,
) -> [Div; 2] {
    let url = row.url.clone();
    let [reference_key, number_key, title_key] =
        ["reference", "number", "title"].map(|part| format!("{key}-{part}"));
    [
        div()
            .debug_selector(move || reference_key)
            .flex()
            .min_w_0()
            .whitespace_nowrap()
            .text_color(rgb(reference))
            .child(div().min_w_0().truncate().child(label_text(row.name())))
            .child(
                div()
                    .id(SharedString::from(page.clone()))
                    .debug_selector(move || page)
                    .flex_none()
                    .hover(|number| number.underline())
                    .on_click(move |_: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    })
                    .child(
                        div()
                            .debug_selector(move || number_key)
                            .child(label_text(&row.numbered())),
                    ),
            ),
        div()
            .debug_selector(move || title_key)
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(rgb(title))
            .children(row.title.as_deref().map(label_text)),
    ]
}

/// A tooltip that says `words`.
pub(in crate::pull_request) fn tooltip(
    words: String,
    theme: &Theme,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (foreground, surface) = (theme.foreground, theme.surface);
    let words = SharedString::from(words);
    move |_, cx| {
        let text = words.clone();
        cx.new(|_| crate::usage::Hint {
            text,
            foreground,
            surface,
        })
        .into()
    }
}

impl SheprdWindow {
    /// The check mark at the end of a row, which `key` names. It has its own
    /// click: the checks, not the pull request's page.
    pub(in crate::pull_request) fn pull_request_checks(
        &self,
        key: String,
        row: &Row,
        checks: Checks,
        size: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = &self.theme;
        let (icon, color, words) = checks_mark(checks, theme);
        let url = format!("{}/checks", row.url);
        let target = match &row.item {
            Some(key) => OriginTarget::OrchestratorItem {
                key: key.clone(),
                url: Some(url),
            },
            None => OriginTarget::ExternalItem { url },
        };
        div()
            .id(SharedString::from(key.clone()))
            .debug_selector(move || key)
            .role(Role::Button)
            .aria_label(checks_label(row.number, checks, theme))
            .tooltip(tooltip(words, theme))
            .flex_none()
            .p(px(2.))
            .rounded(px(3.))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme.active)))
            .active(|style| style.opacity(0.6))
            .child(svg().path(icon).size(size).text_color(rgb(color)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_origin_target(&target, Some(DetailTab::Checks), window, cx);
            }))
    }
}
