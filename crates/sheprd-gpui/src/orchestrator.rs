//! The orchestrator as the window shows it: the Pull requests and Issues
//! sections, an item's pages, and the window's handle on each repository's
//! worker. `herdr-orchestrator` owns the records, the database, the readers,
//! and the worker; `docs/orchestrator.md` has the details.
// i18n: migrated

mod host;
mod section;
mod view;

#[cfg(test)]
pub(crate) use host::on_screen;
pub(crate) use host::{LiveCache, Orchestrator, ViewId};
pub(crate) use sheprd_orchestrator::*;
pub(crate) use view::{
    DetailTab, Event, GitLabRead, List, LiveAgent, Look, OrchestratorView, PaneQuery, RepoSpec,
    WorkspaceQuery, check_slot, key_label, pane, review_slot, without_html,
};

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
