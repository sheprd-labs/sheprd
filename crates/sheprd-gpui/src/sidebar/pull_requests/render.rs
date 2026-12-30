//! Drawing the pull requests section: the sidebar's heading, over the very
//! list the right pane of the chat in front draws (`pull_request::list`).
//! Every sidebar layout draws it the same way, with the text size and row
//! padding its metrics give.

use crate::{
    SheprdWindow,
    direction::Logical,
    i18n::fl,
    pull_request::list::Look,
    sidebar::{label_text, layout, render::header},
};
use gpui::{prelude::*, *};

/// The most of the sidebar's height the section takes. The agents list keeps
/// the rest, and the section's own list scrolls past it.
const SHARE: f32 = 0.3;

fn glyph(folded: bool) -> &'static str {
    if folded {
        crate::direction::glyph("\u{25b8}")
    } else {
        "\u{25be}"
    }
}

impl SheprdWindow {
    /// The section between the spaces and the agents, or none while the chat
    /// in front names no pull request.
    pub(in crate::sidebar) fn render_pull_requests_section(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let Some(pulls) = self.front_pull_request_list(cx) else {
            self.sidebar_pull_requests_height.set(0.);
            self.sidebar_pull_requests_open.set(0.);
            return None;
        };
        // Measured as laid out, for the split's drag; see `follow_sidebar_edge`.
        let height = self.sidebar_pull_requests_height.clone();
        let open = self.sidebar_pull_requests_open.clone();
        let heading_height = self.sidebar_pull_requests_heading.clone();
        let font = &self.config.sidebar;
        let theme = &self.theme;
        let look = layout::for_config(&self.config, self.fill());
        let content_x = look.content_x();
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
                        .child(label_text(&pulls.total.to_string()))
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
        let list = (!folded).then(|| {
            let look = Look {
                name: "pull-request",
                text: px(font.size),
                row_padding: px(look.row_padding()),
                gap: px(0.),
                reads_over: None,
            };
            div()
                .id("pull-requests-scroll")
                .debug_selector(|| "pull-requests-scroll".into())
                .role(Role::List)
                .aria_label(fl!("sidebar-pull-requests-label"))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(content_x))
                .child(
                    self.render_pull_request_list(&pulls, look, None, cx)
                        .flex_none(),
                )
        });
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
                .children(list)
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

    /// The gap that keeps a folded section's heading where it was when there
    /// is no `agents_panel` below to take the room its list gave back.
    pub(in crate::sidebar) fn pull_requests_folded_gap(&self, agents_panel: bool) -> Option<Div> {
        let room = self.pull_requests_folded_room();
        (room > 0. && !agents_panel).then(|| div().flex_none().h(px(room)))
    }
}
