//! The pull requests of a chat as a list, drawn by one component wherever
//! the app shows them: the chat's right pane and, for the chat in front, the
//! sidebar's section. The one of the branch the chat's checkout has out
//! leads; every other one the agent worked on or read follows under
//! Mentioned, newest first. A place gives only its [`Look`], so the rows,
//! their order, icons and colors are the same in each.

use super::{
    row::{Row, text, tooltip},
    tone_color,
};
use crate::{SheprdWindow, chat::chats::ChatPane, config::corners, i18n::fl, sidebar::label_text};
use gpui::{prelude::*, *};
use sheprd_chat_protocol::PullRequest;

/// Pull requests a list draws; a line under them counts the rest.
pub(crate) const MAX_ROWS: usize = 24;
/// The size of a row's status icon.
const ICON: f32 = 11.;
/// How far a row's hover background reaches past its text.
const OVERHANG: f32 = 4.;

/// How one place draws the list: its text size and spacing, and the prefix
/// that names its elements apart from the other place's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look<'a> {
    pub(crate) name: &'static str,
    pub(crate) text: Pixels,
    /// Above and below each row's text, inside its hover background.
    pub(crate) row_padding: Pixels,
    /// Between rows.
    pub(crate) gap: Pixels,
    /// The pane of the chat over which a row's click opens the description.
    /// Without one the click opens the page on GitHub.
    pub(crate) reads_over: Option<&'a str>,
}

/// The pull requests a chat's list names, in its order.
pub(crate) struct Named<'a> {
    /// The one of the branch the chat's checkout has out.
    pub(crate) own: Option<PullRequest>,
    /// The others, newest first.
    pub(crate) mentioned: Vec<&'a PullRequest>,
}

impl Named<'_> {
    pub(crate) fn len(&self) -> usize {
        self.mentioned.len() + usize::from(self.own.is_some())
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &PullRequest> + Clone {
        self.own.iter().chain(self.mentioned.iter().copied())
    }
}

/// A chat's list, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct List {
    /// At most [`MAX_ROWS`] of them, the branch's own first.
    pub(crate) rows: Vec<Row>,
    /// Whether the first row is the branch's own.
    pub(crate) own: bool,
    /// How many there are, drawn or not.
    pub(crate) total: usize,
    /// The branch's own has work that waits for a commit.
    pub(crate) uncommitted: bool,
    /// No GitHub account is signed in on any device, so every row is drawn
    /// without what GitHub says of it.
    pub(crate) signed_out: bool,
}

/// The colors of a row's icon, name and number, and of its title: the
/// branch's own one's title takes the same color, a mentioned one's is
/// muted. One whose standing is not known yet takes the text color: gray
/// would read as a status.
pub(crate) fn row_colors(
    own: bool,
    tone: Option<super::Tone>,
    theme: &crate::config::Theme,
) -> (u32, u32) {
    let state = tone.map_or(theme.foreground, |tone| tone_color(tone, theme));
    (state, if own { state } else { theme.muted })
}

impl SheprdWindow {
    /// The pull requests `chat`'s list names, in its order.
    pub(crate) fn pull_requests_named<'a>(&self, chat: &'a ChatPane) -> Named<'a> {
        let own = self.chat_own_pull_request(chat);
        let mentioned = chat
            .session
            .transcript()
            .mentioned_pull_requests(own.as_ref())
            .collect();
        Named { own, mentioned }
    }

    /// `chat`'s list. Reads only what the window holds.
    pub(crate) fn pull_request_list(&self, chat: &ChatPane, cx: &App) -> List {
        let named = self.pull_requests_named(chat);
        let own = named.own.is_some();
        List {
            rows: self.rows_of_pull_requests(named.iter().take(MAX_ROWS), cx),
            own,
            total: named.len(),
            uncommitted: own && self.chat_uncommitted(chat, cx),
            signed_out: self.github_signed_out(),
        }
    }

    /// Draws `list` in `look`. `details` go under the branch's own row: what
    /// a place tells of that one beyond its row.
    pub(crate) fn render_pull_request_list(
        &self,
        list: &List,
        look: Look<'_>,
        mut details: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = &self.theme;
        let mut rows: Vec<AnyElement> = Vec::with_capacity(list.rows.len() + 1);
        for (index, row) in list.rows.iter().enumerate() {
            let own = list.own && index == 0;
            if index == usize::from(list.own) {
                rows.push(
                    div()
                        .debug_selector(move || format!("{}-mentioned", look.name))
                        .text_size(look.text * 0.92)
                        .text_color(rgb(theme.muted))
                        .child(fl!("chat-rail-mentioned"))
                        .into_any_element(),
                );
            }
            let drawn = self.pull_request_row(index, row, own, own && list.uncommitted, look, cx);
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(6.))
                    .child(drawn)
                    .children(own.then(|| details.take()).flatten())
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(look.gap)
            .children(rows)
            .children((list.total > list.rows.len()).then(|| {
                div()
                    .debug_selector(move || format!("{}-more", look.name))
                    .text_size(look.text)
                    .text_color(rgb(theme.muted))
                    .child(fl!("chat-more", count = list.total - list.rows.len()))
            }))
            .children(list.signed_out.then(|| self.pull_request_sign_in(look, cx)))
    }

    /// The one line that says why no row has a title, cut at its end where
    /// the place is narrow; the tooltip has all of it. A click opens the
    /// GitHub account menu.
    fn pull_request_sign_in(&self, look: Look<'_>, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = &self.theme;
        let key = format!("{}-sign-in", look.name);
        let words = fl!("chat-rail-pull-requests-sign-in");
        div()
            .id(SharedString::from(key.clone()))
            .debug_selector(move || key)
            .role(Role::Button)
            .aria_label(words.clone())
            .tooltip(tooltip(words.clone(), theme))
            .flex_none()
            .truncate()
            .mx(px(-OVERHANG))
            .px(px(OVERHANG))
            .py(look.row_padding)
            .rounded(px(corners::SMALL))
            .cursor_pointer()
            .hover(|line| line.bg(rgb(theme.active)))
            .text_size(look.text * 0.92)
            .text_color(rgb(theme.muted))
            .child(label_text(&words))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_github_accounts(window, cx);
            }))
    }

    fn pull_request_row(
        &self,
        index: usize,
        row: &Row,
        own: bool,
        uncommitted: bool,
        look: Look<'_>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = &self.theme;
        let (color, title_color) = row_colors(own, row.tone, theme);
        let key = format!("{}-{index}", look.name);
        let page = format!("{}-page-{index}", look.name);
        let [reference, title] = text(row, &key, page, color, title_color);
        let mark = look.text * 0.9;
        let url = row.url.clone();
        let pane = look.reads_over.map(str::to_owned);
        div()
            .id(SharedString::from(key.clone()))
            .debug_selector({
                let key = key.clone();
                move || key
            })
            .role(Role::Button)
            .aria_label(row.spoken())
            .tooltip(tooltip(row.full(), theme))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .mx(px(-OVERHANG))
            .px(px(OVERHANG))
            .py(look.row_padding)
            .rounded(px(corners::SMALL))
            .cursor_pointer()
            .hover(|row| row.bg(rgb(theme.active)))
            .text_size(look.text)
            .child(
                svg()
                    .flex_none()
                    .path("icons/pull-request.svg")
                    .size(px(ICON))
                    .text_color(rgb(color)),
            )
            .child(reference.font_weight(FontWeight::SEMIBOLD))
            .child(title.when(own, |title| title.font_weight(FontWeight::SEMIBOLD)))
            // The branch's own one says when work still waits for a commit,
            // with the checkout's own pencil.
            .when(uncommitted, |line| {
                let key = format!("{}-dirty", look.name);
                line.child(
                    div().flex_none().child(
                        crate::icons::uncommitted(theme, f32::from(look.text) * 1.1)
                            .debug_selector(move || key),
                    ),
                )
            })
            .children(row.checks.map(|checks| {
                let key = format!("{}-checks-{index}", look.name);
                self.pull_request_checks(key, row, checks, mark, cx)
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                match &pane {
                    Some(pane) if !event.modifiers().secondary(cx) => {
                        this.read_chat_pull_request(pane, &url, own, window, cx);
                    }
                    Some(_) | None => cx.open_url(&url),
                }
            }))
    }
}
