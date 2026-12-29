//! Drawing the pull requests section. Every sidebar layout draws it the
//! same way, from the look its metrics give: its heading case, row padding,
//! and highlight. Nothing here reads anything but the prepared rows.

use super::{Checks, Row, Standing};
use crate::{
    SheprdWindow,
    config::Theme,
    direction::Logical,
    i18n::fl,
    orchestrator::{CheckState, DetailTab, check_slot, review_slot},
    pull_request::{Tone, tone_color},
    sidebar::{
        cell::RowState,
        label_text,
        layout::{self, SidebarLook},
        line_height,
        render::header,
    },
    space_origin::OriginTarget,
};
use gpui::{prelude::*, *};

/// The most of the sidebar's height the section takes. The agents list keeps
/// the rest, and the section's own list scrolls past it.
const SHARE: f32 = 0.3;

fn slot_color(theme: &Theme, slot: usize) -> u32 {
    theme.ink(theme.palette[slot])
}

/// The icon and color of a row's status.
fn standing_mark(standing: Standing, theme: &Theme) -> (&'static str, u32) {
    match standing {
        Standing::Approved => (
            "icons/pass.svg",
            slot_color(theme, review_slot(crate::orchestrator::Review::Approved)),
        ),
        Standing::ChangesRequested => (
            "icons/error.svg",
            slot_color(
                theme,
                review_slot(crate::orchestrator::Review::ChangesRequested),
            ),
        ),
        Standing::Pending => (
            "icons/pull-request.svg",
            slot_color(theme, review_slot(crate::orchestrator::Review::Required)),
        ),
        Standing::Merged => ("icons/git-branch.svg", tone_color(Tone::Merged, theme)),
        Standing::Draft => ("icons/pencil.svg", tone_color(Tone::Muted, theme)),
        Standing::Closed => ("icons/close.svg", tone_color(Tone::Attention, theme)),
        Standing::Plain(tone) => (
            "icons/pull-request.svg",
            tone.map_or_else(|| theme.subtext(), |tone| tone_color(tone, theme)),
        ),
    }
}

fn standing_word(standing: Standing) -> Option<String> {
    Some(match standing {
        Standing::Approved => fl!("orchestrator-review-approved"),
        Standing::ChangesRequested => fl!("orchestrator-review-changes"),
        Standing::Pending => fl!("sidebar-pull-request-pending"),
        Standing::Merged => fl!("orchestrator-standing-merged"),
        Standing::Draft => fl!("orchestrator-badge-draft"),
        Standing::Closed => fl!("orchestrator-standing-closed"),
        Standing::Plain(_) => return None,
    })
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

fn glyph(folded: bool) -> &'static str {
    if folded {
        crate::direction::glyph("\u{25b8}")
    } else {
        "\u{25be}"
    }
}

impl SheprdWindow {
    /// The section between the spaces and the agents, or none while the
    /// selected workspace's chats work on no pull request.
    pub(in crate::sidebar) fn render_pull_requests_section(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (rows, total) = self.pull_request_rows(cx);
        if total == 0 {
            self.sidebar_pull_requests_height.set(0.);
            self.sidebar_pull_requests_open.set(0.);
            return None;
        }
        // Measured as laid out, for the split's drag; see `follow_sidebar_edge`.
        let height = self.sidebar_pull_requests_height.clone();
        let open = self.sidebar_pull_requests_open.clone();
        let heading_height = self.sidebar_pull_requests_heading.clone();
        let font = &self.config.sidebar;
        let theme = &self.theme;
        let look = layout::for_config(&self.config, self.fill());
        let folded = self.sidebar_pull_requests_folded;
        let label = if folded {
            fl!("sidebar-pull-requests-unfold")
        } else {
            fl!("sidebar-pull-requests-fold")
        };
        let heading = header(
            "pull-requests",
            &fl!("sidebar-header-pull-requests"),
            font,
            theme,
            look,
        )
        .id("pull-requests-fold")
        .role(Role::Button)
        .aria_label(label)
        .justify_between()
        .cursor_pointer()
        .child(
            div()
                .row()
                .gap(px(look.density.gap()))
                .text_color(rgb(theme.muted))
                // The count shows while the list is folded away.
                .children(folded.then(|| {
                    div()
                        .debug_selector(|| "pull-requests-count".into())
                        .child(label_text(&total.to_string()))
                }))
                .child(label_text(glyph(folded))),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.sidebar_pull_requests_folded = !this.sidebar_pull_requests_folded;
            cx.notify();
        }))
        .relative()
        .child(
            canvas(
                move |bounds, _, _| heading_height.set(f32::from(bounds.size.height)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        let mut list = div()
            .id("pull-requests-scroll")
            .debug_selector(|| "pull-requests-scroll".into())
            .role(Role::List)
            .aria_label(fl!("sidebar-pull-requests-label"))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if !folded {
            for (index, row) in rows.iter().enumerate() {
                list = list.child(self.pull_request_row(index, row, look, cx));
            }
            if total > rows.len() {
                list = list.child(
                    div()
                        .debug_selector(|| "pull-requests-more".into())
                        .px(px(look.content_x()))
                        .text_color(rgb(theme.muted))
                        .truncate()
                        .child(label_text(&fl!(
                            "sidebar-pull-requests-more",
                            count = total - rows.len()
                        ))),
                );
            }
        }
        Some(
            div()
                .debug_selector(|| "pull-requests-section".into())
                .relative()
                .flex()
                .flex_col()
                // It shrinks first when room is short, and never takes more
                // than its share, so the agents list stays in view.
                .flex_shrink(1.)
                .min_h_0()
                .max_h(relative(SHARE))
                .overflow_hidden()
                .child(heading)
                .when(!folded, |section| section.child(list))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            let laid_out = f32::from(bounds.size.height);
                            height.set(laid_out);
                            if !folded {
                                open.set(laid_out);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                ),
        )
    }

    /// The room the list took before it was folded, which the section keeps
    /// out of the spaces above while folded: the agents below take it, so
    /// the heading stays under the pointer. Zero while unfolded or hidden.
    pub(in crate::sidebar) fn pull_requests_folded_room(&self) -> f32 {
        if !self.sidebar_pull_requests_folded || self.sidebar_pull_requests_height.get() <= 0. {
            return 0.;
        }
        (self.sidebar_pull_requests_open.get() - self.sidebar_pull_requests_heading.get()).max(0.)
    }

    fn pull_request_row(
        &self,
        index: usize,
        row: &Row,
        look: SidebarLook,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let font = &self.config.sidebar;
        let theme = &self.theme;
        let key = format!("pull-request-{index}");
        let (icon, tint) = standing_mark(row.standing, theme);
        let title = row.title.clone().unwrap_or_else(|| row.repo.clone());
        let spoken = match standing_word(row.standing) {
            Some(state) => fl!(
                "sidebar-pull-request-spoken",
                number = row.number,
                title = title.as_str(),
                state = state
            ),
            None => fl!(
                "sidebar-pull-request-spoken-plain",
                number = row.number,
                title = title.as_str()
            ),
        };
        let url = row.url.clone();
        let line = line_height(font);
        let mark_size = px(font.size * 0.9);
        let first = div()
            .row()
            .items_center()
            .gap(px(look.density.gap().max(4.)))
            .h(px(line))
            .child(
                svg()
                    .flex_none()
                    .path(icon)
                    .size(mark_size)
                    .text_color(rgb(tint)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme.muted))
                    .child(label_text(&format!("#{}", row.number))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(label_text(&title)),
            )
            .children(
                row.checks
                    .map(|checks| self.pull_request_checks(index, row, checks, cx)),
            );
        let target = OriginTarget::ExternalItem { url };
        look.hover_group(
            div()
                .id(("sidebar-pull-request", index))
                .debug_selector({
                    let key = key.clone();
                    move || key.clone()
                })
                .role(Role::Button)
                .aria_label(spoken),
        )
        .relative()
        .w_full()
        .flex_none()
        .flex_col()
        .px(px(look.content_x()))
        .py(px(look.row_padding()))
        .cursor_pointer()
        .active(|style| style.opacity(0.7))
        .child(look.highlight(&key, RowState::default(), theme))
        .child(first)
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.open_origin_target(&target, None, window, cx);
        }))
    }

    /// The check mark at the end of a row. It has its own click: the checks,
    /// not the pull request's page.
    fn pull_request_checks(
        &self,
        index: usize,
        row: &Row,
        checks: Checks,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = &self.theme;
        let (icon, color, words) = checks_mark(checks, theme);
        let (foreground, surface) = (theme.foreground, theme.surface);
        let url = format!("{}/checks", row.url);
        let target = match &row.item {
            Some(key) => OriginTarget::OrchestratorItem {
                key: key.clone(),
                url: Some(url),
            },
            None => OriginTarget::ExternalItem { url },
        };
        div()
            .id(("pull-request-checks", index))
            .debug_selector(move || format!("pull-request-checks-{index}"))
            .role(Role::Button)
            .aria_label(checks_label(row.number, checks, theme))
            .tooltip(move |_, cx| {
                cx.new(|_| crate::usage::Hint {
                    text: words.clone().into(),
                    foreground,
                    surface,
                })
                .into()
            })
            .flex_none()
            .p(px(2.))
            .rounded(px(3.))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme.active)))
            .active(|style| style.opacity(0.6))
            .child(
                svg()
                    .path(icon)
                    .size(px(self.config.sidebar.size * 0.9))
                    .text_color(rgb(color)),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_origin_target(&target, Some(DetailTab::Checks), window, cx);
            }))
    }
}
