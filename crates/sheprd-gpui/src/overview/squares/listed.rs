//! Agents as the sidebar lists them, for the squares: which one a row is,
//! and rows for the Herdr 2 agents the Overview's page leaves out, those on
//! other hosts and in workspaces this window has not shown since launch.
// i18n: migrated

use crate::{
    SheprdWindow,
    core_terminals::Host,
    notifications::safe_text,
    overview::{Key, Open, Row, State, core::ENDPOINT, place::Place},
    sidebar::{AgentTarget, Listed},
};
use gpui::App;
use sheprd_backend::TerminalId;
use std::{collections::HashSet, time::SystemTime};

/// Untrusted titles are cut here, as the page's are.
const TITLE_LIMIT: usize = 200;

impl SheprdWindow {
    /// The agent `row` stands for, with its host's index.
    pub(in crate::overview) fn listed_square(&self, row: &Row) -> Option<(usize, Listed<'_>)> {
        let index = self
            .endpoints
            .iter()
            .position(|endpoint| endpoint.id == row.endpoint)?;
        let terminal = match &row.open {
            Open::Pane { pane, .. } => {
                let snapshot = self.live_at(index).snapshot.as_deref()?;
                let agent = snapshot
                    .agents
                    .iter()
                    .find(|agent| agent.pane_id == *pane)?;
                return Some((index, Listed::Herdr1 { agent, snapshot }));
            }
            Open::Core { terminal, .. } => terminal.as_str(),
            Open::Listed { terminal, .. } => terminal.as_str(),
        };
        self.listed_core_agents(index)?
            .agents
            .into_iter()
            .find(|core| core.agent.pane == terminal)
            .map(|core| (index, Listed::Core(core)))
    }

    /// Whether `row` is a Herdr 2 agent in a muted tab, workspace or device;
    /// a Herdr 1 row carries its own mute.
    pub(crate) fn square_silenced(&self, row: &Row, cx: &App) -> bool {
        let terminal = match &row.open {
            Open::Pane { .. } => return false,
            Open::Core { terminal, .. } => Some(terminal.clone()),
            Open::Listed { terminal, .. } => TerminalId::new(terminal.as_str()).ok(),
        };
        let host = self
            .endpoints
            .iter()
            .find(|endpoint| endpoint.id == row.endpoint)
            .map(|endpoint| Host::of(&crate::browser::scope(endpoint)));
        terminal
            .zip(host)
            .is_some_and(|(terminal, host)| self.core_terminal_silenced(&host, &terminal, cx))
    }

    /// A row for every Herdr 2 agent `rows`, the page's, has none for.
    pub(super) fn listed_square_rows(&self, rows: &[Row], now: SystemTime, cx: &App) -> Vec<Row> {
        // The page has only this computer's.
        let known: HashSet<&str> = rows
            .iter()
            .filter_map(|row| match &row.open {
                Open::Core { terminal, .. } => Some(terminal.as_str()),
                _ => None,
            })
            .collect();
        let mut listed = Vec::new();
        for (index, endpoint) in self.endpoints.iter().enumerate() {
            let Some(cores) = self
                .listed_core_agents(index)
                .filter(|cores| endpoint.enabled && cores.answers)
            else {
                continue;
            };
            let local = !endpoint.connection.target.is_remote();
            let owner = if local { ENDPOINT } else { &endpoint.id };
            for core in cores.agents {
                if local && known.contains(core.agent.pane.as_str()) {
                    continue;
                }
                let agent = Listed::Core(core);
                let AgentTarget::Core {
                    workspace,
                    tab,
                    terminal,
                } = agent.target()
                else {
                    continue;
                };
                let name = agent.name().to_owned();
                let folder = core.info.and_then(|info| info.cwd.as_deref());
                let mut row = Row {
                    // As the page keys it, so its marks hold here too.
                    key: Key::Agent {
                        endpoint: owner.to_owned(),
                        checkout: folder
                            .map_or_else(|| terminal.clone(), |cwd| cwd.display().to_string()),
                        agent: name.clone(),
                    },
                    state: State::of(self.listed_reading(index, &agent).turn()),
                    title: self
                        .listed_pane_name(&agent, cx)
                        .map(|title| safe_text(&title, TITLE_LIMIT).trim().to_owned())
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| name.clone()),
                    said: None,
                    detail: name,
                    identity: agent.identity().map(str::to_owned),
                    workspace: agent
                        .place()
                        .map(|(workspace, _)| workspace.to_owned())
                        .unwrap_or_default(),
                    branch: None,
                    place: Place::of_folder(folder),
                    doing: None,
                    host: endpoint.label.clone(),
                    endpoint: endpoint.id.clone(),
                    since: None,
                    pr: None,
                    open: Open::Listed {
                        owner: owner.to_owned(),
                        tab,
                        terminal,
                        workspace,
                    },
                    // `square_silenced` tells, for the page's rows too.
                    muted: false,
                };
                // The page's clock knows only its own rows.
                row.since = match self.overview.squares.find(&row.pick()) {
                    Some(known) if known.row.state == row.state => known.row.since,
                    _ => Some(now),
                };
                listed.push(row);
            }
        }
        listed
    }
}
