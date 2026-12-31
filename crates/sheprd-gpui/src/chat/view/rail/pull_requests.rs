//! The rail's Pull requests section: the chat's list, which
//! `pull_request::list` draws, with where the pull request of the branch the
//! chat's checkout has out stands (see `status`) under its row when known.

use super::{Heading, LINE, chat_section_rows};
use crate::{
    SheprdWindow,
    automations::{WebhookLink, ago, unix_now},
    chat::{Surface, chats::ChatPane, pr_descriptions, rail_folds::RailSection},
    i18n::fl,
    pull_request::{Tone, list::Look},
};
use gpui::{prelude::*, *};
use sheprd_chat_protocol::PullRequest;

/// What a row shows of a pull request beyond its number.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) title: Option<String>,
    pub(crate) tone: Option<Tone>,
}

/// The tone a listed item's own state word gives, when it settles one:
/// what the section knows of a pull request no checkout looked up.
pub(super) fn state_tone(state: &str) -> Option<Tone> {
    match state.to_ascii_lowercase().as_str() {
        "merged" => Some(Tone::Merged),
        "closed" => Some(Tone::Attention),
        _ => None,
    }
}

impl SheprdWindow {
    /// The endpoint index and workspace id the chat's pane belongs to.
    pub(crate) fn chat_workspace_id(&self, chat: &ChatPane) -> Option<(usize, String)> {
        let route = matches!(chat.target.surface, Surface::Herdr)
            .then(|| self.selected_chat_route())
            .flatten();
        let (index, id) = self.chat_workspace_via(chat, route.as_ref())?;
        Some((index, id.to_owned()))
    }

    /// Whether the chat's checkout has uncommitted changes, as its sidebar
    /// row's pencil says: a commit is still waiting.
    pub(crate) fn chat_uncommitted(&self, chat: &ChatPane, cx: &App) -> bool {
        let Some((index, id)) = self.chat_workspace_id(chat) else {
            return false;
        };
        let Some(source) = self.uncommitted_source(index, cx) else {
            return false;
        };
        let sessions = self.sessions(index);
        sessions
            .each()
            .find_map(|session| session.workspace(&id))
            .and_then(|workspace| source.of(workspace))
            .unwrap_or(false)
    }

    /// How the selected host's chats are reached, as a Herdr pane's chat
    /// must be to be one of that host's panes.
    pub(crate) fn selected_chat_route(&self) -> Option<crate::chat::Route> {
        let endpoint = self.endpoints.get(self.selected_endpoint)?;
        crate::chat::discovery::route(&endpoint.connection.target, &self.live)
    }

    /// [`Self::chat_workspace_id`], given the selected host's route so a walk
    /// over many chats works it out once, and borrowing the workspace id.
    pub(crate) fn chat_workspace_via(
        &self,
        chat: &ChatPane,
        selected_route: Option<&crate::chat::Route>,
    ) -> Option<(usize, &str)> {
        match &chat.target.surface {
            Surface::Herdr => {
                // A Herdr pane id is only unique on its own host. The
                // snapshot is the selected host's, so a chat reached by
                // another route is not one of its panes.
                if selected_route != Some(&chat.target.route) {
                    return None;
                }
                let snapshot = self.live.snapshot.as_deref()?;
                let pane = snapshot
                    .panes
                    .iter()
                    .find(|pane| pane.pane_id == chat.target.pane_id)?;
                Some((self.selected_endpoint, pane.workspace_id.as_str()))
            }
            Surface::Core(_) | Surface::RemoteCore { .. } => {
                let tab = match &chat.target.surface {
                    Surface::RemoteCore { host, terminal } => {
                        self.core_terminals.tab_of_on(host, terminal)
                    }
                    Surface::Core(terminal) => self.core_terminals.tab_of(terminal),
                    Surface::Herdr => None,
                }?;
                let (scope, id) = self.core_terminals.tab_workspace(tab)?;
                let index = self
                    .endpoints
                    .iter()
                    .position(|endpoint| crate::browser::scope(endpoint) == *scope)?;
                Some((index, id.as_str()))
            }
        }
    }

    /// The pull request of the branch the chat's workspace has out, as its
    /// sidebar row knows it, whether or not the agent touched it.
    pub(crate) fn chat_own_pull_request(&self, chat: &ChatPane) -> Option<PullRequest> {
        let (index, id) = self.chat_workspace_id(chat)?;
        self.workspace_own_pull_request(index, &id)
    }

    /// The pull request of the branch workspace `id` of endpoint `index` has
    /// out, as its sidebar row knows it.
    pub(crate) fn workspace_own_pull_request(&self, index: usize, id: &str) -> Option<PullRequest> {
        let view = self.endpoint_pr_view(index)?;
        let sessions = self.sessions(index);
        let workspace = sessions.each().find_map(|session| session.workspace(id))?;
        PullRequest::parse(&self.cached_workspace_pr(&view, workspace)?.url)
    }

    /// Records `pr` as what a lookup found for the branch of the Herdr 1
    /// workspace holding `pane`.
    #[cfg(any(test, feature = "mockup"))]
    pub(crate) fn seed_chat_own_pull_request(
        &mut self,
        pane: &str,
        pr: sheprd_github::pull_request::PullRequest,
    ) {
        let sessions = self.sessions(self.selected_endpoint);
        let input = self.live.snapshot.as_deref().and_then(|snapshot| {
            let pane = snapshot.panes.iter().find(|shown| shown.pane_id == pane)?;
            let workspace = sessions.herdr_1.as_ref()?.workspace(&pane.workspace_id)?;
            crate::pull_request::session_workspace_input(
                workspace,
                &crate::pull_request::Origin::Local,
            )
        });
        if let Some(input) = input {
            self.seed_pr(input, pr, std::time::Instant::now());
        }
    }

    /// Makes the checkout of the Herdr 1 workspace holding `pane` the
    /// focused, tracked one, with uncommitted changes, so the top bar shows
    /// its pull request and pencil as the sidebar and rail do.
    #[cfg(feature = "mockup")]
    pub(crate) fn seed_chat_uncommitted(&mut self, pane: &str) {
        let sessions = self.sessions(self.selected_endpoint);
        let input = self.live.snapshot.as_deref().and_then(|snapshot| {
            let pane = snapshot.panes.iter().find(|shown| shown.pane_id == pane)?;
            let workspace = sessions.herdr_1.as_ref()?.workspace(&pane.workspace_id)?;
            crate::pull_request::session_workspace_input(
                workspace,
                &crate::pull_request::Origin::Local,
            )
        });
        if let Some(input) = input {
            let status = crate::git::Status {
                additions: 3,
                deletions: 0,
                untracked: 0,
            };
            self.git = crate::git::Git::fixture(input, status);
        }
    }

    /// What the app's pull request lookups, or else the Pull requests
    /// section, know of `pull`. Nothing after a sign-out: what GitHub said
    /// before it must not show.
    pub(crate) fn chat_pull_request_known(&self, pull: &PullRequest, cx: &App) -> Known {
        if self.github_signed_out() {
            return Known::default();
        }
        if let Some(pr) = self.rail_pull_request(&pull.url) {
            return Known {
                title: Some(pr.title.clone()),
                tone: Some(pr.tone()),
            };
        }
        let Some(view) = self.section_view() else {
            return Known::default();
        };
        view.read(cx)
            .pull_request_at(&pull.url)
            .map(|item| Known {
                title: Some(item.title.clone()),
                tone: state_tone(&item.state),
            })
            .unwrap_or_default()
    }

    /// That the pull request follows GitHub within seconds, when its
    /// repository tells this computer; nothing when it is read on a timer.
    fn render_rail_pull_freshness(&self, repo: &str) -> Option<Div> {
        let said = match self.repository_link(repo)? {
            WebhookLink::Live(at) => fl!("chat-rail-pull-live", ago = ago(at, unix_now())),
            WebhookLink::Waiting => fl!("chat-rail-pull-live-waiting"),
            WebhookLink::Stopped | WebhookLink::Polled => return None,
        };
        Some(
            div()
                .debug_selector(|| "chat-rail-pull-live".into())
                .text_size(self.chat_small_text() * 0.92)
                .text_color(rgb(self.theme.muted))
                .child(said),
        )
    }

    /// What a click on the row of the pull request at `url` does in the right
    /// pane of the chat in `pane`: opens its description over the chat. One
    /// that is not the branch's `own` opens here once it was read; until then
    /// its page does.
    pub(crate) fn read_chat_pull_request(
        &mut self,
        pane: &str,
        url: &str,
        own: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if own || pr_descriptions::here(url, cx) {
            self.open_pr_description(pane, url, window, cx);
        } else {
            cx.open_url(url);
        }
    }

    pub(super) fn render_chat_rail_pull_requests(
        &self,
        chat: &ChatPane,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let list = self.pull_request_list(chat, cx);
        let count = list.total;
        if count == 0 {
            return None;
        }
        let own = list.rows.first().filter(|_| list.own);
        let lead = own
            .filter(|_| !self.github_signed_out())
            .and_then(|own| self.rail_pull_request(&own.url));
        let folded = lead.as_deref().filter(|_| {
            !self
                .chat_rail_fold(chat, RailSection::PullRequests)
                .is_open()
        });
        // Folded, the section still stops what runs, or says where the
        // branch's own one stands: there is no room for both.
        let stop = folded
            .filter(|pr| self.prs_ready_runs(chat, pr))
            .map(|_| self.render_prs_ready_stop(chat, "chat-rail-ready-stop-folded", cx));
        let step = folded.filter(|_| stop.is_none()).map(|pr| {
            let reviewers = self.reviewers_for(&pr.url);
            super::verdict::Verdict::of(pr, &reviewers).headline()
        });
        let summary = own.and_then(|own| self.render_rail_description_lead(chat, &own.url, cx));
        let freshness = own.and_then(|own| self.render_rail_pull_freshness(&own.repo));
        let any = summary.is_some() || lead.is_some() || freshness.is_some();
        let details = any.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(summary)
                .children(
                    lead.as_deref()
                        .map(|pr| self.render_chat_rail_status(chat, pr, 0, cx)),
                )
                .children(freshness)
                .into_any_element()
        });
        // Enough for the status with every check and reviewer it can list.
        // The description's first lines come with it.
        let status_rows = if lead.is_some() { 28. } else { 0. };
        let look = Look {
            name: "chat-rail-pull-request",
            text: self.chat_small_text(),
            row_padding: px(2.),
            gap: px(8.),
            reads_over: Some(&chat.target.pane_id),
        };
        let body = self
            .render_pull_request_list(&list, look, details, cx)
            .debug_selector(|| "chat-pull-requests".into());
        Some(self.render_chat_rail_section(
            chat,
            RailSection::PullRequests,
            Heading {
                badge_color: rgb(self.theme.muted),
                action: stop,
                below_header: None,
                full: chat_section_rows(count) * LINE * 2.5 + status_rows * LINE,
                step,
                summary: count.to_string(),
                title: fl!("chat-rail-pull-requests"),
            },
            body,
            cx,
        ))
    }
}
