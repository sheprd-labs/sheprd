//! Finding and revealing an Orchestrator item from elsewhere in the window,
//! such as a workspace/tab origin indicator.

use super::{
    OrchestratorView,
    rows::{self, Tab},
};
use crate::orchestrator::{Item, PrStatus, Provider};
use gpui::{Context, ScrollStrategy};
use std::collections::HashMap;

impl OrchestratorView {
    /// The listed GitHub pull request at `url`, from any repository.
    pub(crate) fn pull_request_at(&self, url: &str) -> Option<&Item> {
        self.listed()
            .flat_map(|(_, items, _)| items)
            .filter(|item| item.github_pull_request().is_some())
            .find(|item| {
                item.url
                    .as_deref()
                    .is_some_and(|known| known.eq_ignore_ascii_case(url))
            })
    }

    /// Each listed GitHub pull request whose lowercased URL is in `urls`,
    /// with the status GitHub last gave it, in one pass over the listed
    /// items. Keyed by that lowercased URL.
    pub(crate) fn pull_requests_in(
        &self,
        urls: &std::collections::HashSet<String>,
    ) -> HashMap<String, (&Item, Option<&PrStatus>)> {
        let mut found = HashMap::new();
        for repo in &self.repos {
            let statuses = &repo.snapshot.pr_status;
            for item in repo.snapshot.items.iter() {
                let Some(url) = item.url.as_deref().map(str::to_ascii_lowercase) else {
                    continue;
                };
                if item.github_pull_request().is_some() && urls.contains(&url) {
                    found
                        .entry(url)
                        .or_insert((item, rows::status_of(item, statuses)));
                }
            }
        }
        found
    }

    /// Any listed item (issue, pull request, or task) at `url`, from any
    /// repository.
    pub(crate) fn item_by_url(&self, url: &str) -> Option<&Item> {
        self.listed().flat_map(|(_, items, _)| items).find(|item| {
            item.url
                .as_deref()
                .is_some_and(|known| known.eq_ignore_ascii_case(url))
        })
    }

    /// Which Orchestrator list shows the item named by `key`.
    pub(crate) fn tab_for_item(&self, key: &str) -> Option<Tab> {
        let item = self.item(key)?;
        Some(
            if item.pull_request.is_some() || item.key.native_id.starts_with("pr/") {
                Tab::PullRequests
            } else if item.key.source.provider == Provider::Beads && self.has_tasks() {
                Tab::Tasks
            } else {
                Tab::Issues
            },
        )
    }

    /// Opens the item named by `key` on `tab` with its row revealed, selected,
    /// and scrolled to, whatever the search and filters would hide, and a
    /// pull request's page `page` in front instead of its conversation, such
    /// as its checks; returns false when the section has no such item.
    pub(crate) fn open_item_page(
        &mut self,
        key: &str,
        tab: Tab,
        page: Option<super::DetailTab>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = self.item(key) else {
            return false;
        };
        let pull_request = item.github_pull_request().is_some();
        let key = key.to_owned();
        // Before the page opens: another list's tab closes the open page.
        self.show_list(tab, cx);
        // The row is rebuilt before the page opens, so the page reads the
        // checkout the row shows: with two holding it, the one with a run.
        self.revealed = Some(key.clone());
        self.selected = Some(key.clone());
        self.detail = Some(super::Detail {
            key: key.clone(),
            tab: if pull_request {
                super::DetailTab::Conversation
            } else {
                super::DetailTab::Description
            },
        });
        self.refresh_rows();
        self.open_detail(key.clone(), cx);
        if pull_request
            && let Some(page) = page
            && let Some(detail) = self.detail.as_mut()
        {
            detail.tab = page;
            self.follow_pull_request();
        }
        self.scroll
            .scroll_to_item(self.line_of(&key), ScrollStrategy::Center);
        cx.notify();
        true
    }

    /// Opens the merge methods of the open pull request `key`, as its Merge
    /// button does, for the sidebar's merge button, which opened its page
    /// first. They show once the page reads the pull request and finds it
    /// mergeable, stack included; until then the page itself is the
    /// feedback. Returns false when another item is open.
    pub(crate) fn offer_merge(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.detail.as_ref().is_none_or(|detail| detail.key != key) {
            return false;
        }
        self.merge_open = true;
        cx.notify();
        true
    }

    /// Opens the item named by `key` on its list (Pull requests, Tasks, or
    /// Issues) with its row revealed, selected, and scrolled to, whatever the
    /// search and filters would hide; `None` when the section has no such item.
    #[cfg(test)]
    pub(crate) fn open_item(&mut self, key: &str, cx: &mut Context<Self>) -> Option<Tab> {
        let tab = self.tab_for_item(key)?;
        self.open_item_page(key, tab, None, cx).then_some(tab)
    }
}
