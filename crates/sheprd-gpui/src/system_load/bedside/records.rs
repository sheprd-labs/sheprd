//! The coding agents (`G`) and jobs (`J`) a bedside daemon reports, read
//! from its JSON into what Sheprd shows of them (docs/PROTOCOL.md in
//! bedside, "`G` object" and "`J` objects"). Fields Sheprd does not show
//! are skipped, and a field the daemon leaves out or sends as `null`
//! reads as none, so newer daemons' additions change nothing here.

use super::failed;
use bedside_client::ConnError;
use serde::Deserialize;

/// What a coding-agent session is doing, as the daemon judges it.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AgentState {
    /// Its log was written lately, its processes are busy, or a turn is
    /// open.
    Working,
    /// Its process runs but does nothing: waiting for its user.
    Idle,
    /// No process, a log written lately; or a state this Sheprd does not
    /// know.
    #[default]
    #[serde(other)]
    Recent,
}

/// One coding-agent session (`G`'s `live`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Agent {
    /// `claude`, `codex`, ...
    pub kind: String,
    pub state: AgentState,
    pub model: Option<String>,
    /// When it started, Unix seconds.
    pub start: Option<i64>,
    /// Its process tree's CPU, % of a core.
    pub cpu: Option<f64>,
    /// Resident memory, bytes.
    pub rss: Option<u64>,
    /// Tokens per minute.
    pub tok_min: Option<f64>,
    /// Cost so far, USD.
    pub cost: Option<f64>,
    /// With details only: the repository, branch and title.
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub subagents: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Agents {
    live: Vec<Agent>,
}

/// The sessions of a `G` answer.
pub(crate) fn agents(json: &[u8]) -> crate::Result<Vec<Agent>> {
    serde_json::from_slice::<Agents>(json)
        .map(|agents| agents.live)
        // i18n: data
        .map_err(|_| failed(ConnError::corrupt("agents")))
}

/// What a running job uses now (`J`'s `now`), in real units.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct JobNow {
    /// Cores.
    pub cpu: Option<f64>,
    /// MiB.
    pub mem: Option<f64>,
    /// Watts.
    pub w: Option<f64>,
}

/// One running job (`J`'s `live`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Job {
    pub lease: Option<String>,
    pub unit: Option<String>,
    pub label: Option<String>,
    /// Who asked for it.
    #[serde(rename = "as")]
    pub requester: Option<String>,
    /// When it started, Unix seconds.
    pub start: Option<i64>,
    pub now: JobNow,
    /// The coding agent running it, if one does.
    pub agent_kind: Option<String>,
}

impl Job {
    /// What it is called: its label, else its unit, else its lease.
    pub fn name(&self) -> &str {
        [&self.label, &self.unit, &self.lease]
            .into_iter()
            .find_map(|name| name.as_deref().filter(|name| !name.is_empty()))
            .unwrap_or_default()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Jobs {
    live: Vec<Job>,
}

/// The running jobs of a `J` answer.
pub(crate) fn jobs(json: &[u8]) -> crate::Result<Vec<Job>> {
    serde_json::from_slice::<Jobs>(json)
        .map(|jobs| jobs.live)
        // i18n: data
        .map_err(|_| failed(ConnError::corrupt("jobs")))
}
