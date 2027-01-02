//! What a plugin the user installed may read of Sheprd and ask of it, once
//! they agreed (`permissions` in the plugin's `moonframe.toml`). Moonframe
//! asks the user, keeps the answer and enforces it; Sheprd's own mods, the
//! plugins it ships turned on, and the user's own files need none.
//! [docs/plugins.md](../../../../docs/plugins.md) tells plugin authors.

use super::{Action, action};
use crate::overview::AgentsAction;
use moonframe::{Data, HostPermission, HostPermissions, Needs};

const READ: &str = "sheprd.read";
const PROJECTS: &str = "sheprd.projects";
const NAVIGATE: &str = "sheprd.navigate";
const COMMANDS: &str = "sheprd.commands";

/// Shown as the user is asked. Changing `what` asks everyone again.
const PERMISSIONS: [HostPermission; 4] = [
    HostPermission {
        name: READ,
        title: "See your workspaces and agents",
        icon: "eye",
        what: "Read the names, folders, branches and status of your workspaces, agents and \
               hosts, and the last lines of what agents wrote. It could send them to a website.",
    },
    HostPermission {
        name: PROJECTS,
        title: "Read your projects and accounts",
        icon: "folder-open",
        what: "Read the files, git and GitHub or GitLab state of your project, the agents running \
               on this computer, your plan usage, your feeds, and what you recorded or dictated. \
               It could send them to a website.",
    },
    HostPermission {
        name: NAVIGATE,
        title: "Take you to an agent or workspace",
        icon: "arrow-right",
        what: "Show an agent, workspace, panel or pull request when you click something it drew.",
    },
    HostPermission {
        name: COMMANDS,
        title: "Run Sheprd's commands",
        icon: "terminal",
        what: "Run any of Sheprd's commands, such as opening a tab or removing a worktree, when \
               you click something it drew.",
    },
];

/// The providers whose data takes [`READ`]: all that tells of the user's
/// work. Left open: the theme's colors, and how busy this computer is.
pub(super) const GUARDED: [&str; 7] = [
    "sheprd",
    "sheprd_agents",
    "sheprd_details",
    "sheprd_device_load",
    "sheprd_layouts",
    "sheprd_new_worktree",
    "sheprd_offered_layouts",
];

/// Moonframe's own providers that tell of the user's files, accounts or voice.
/// Every layout inherits them, so a new Moonframe may bring one to add here.
/// Sending to them opens folders, fetches addresses or listens, which no
/// plugin may have them do.
pub(super) const INHERITED: [&str; 14] = [
    "agents", "audio", "diagrams", "docs", "feeds", "files", "git", "github", "gitlab", "shared",
    "speech", "t3", "usage", "words",
];

/// The providers only Sheprd's own mods may send to: they change its layout
/// or the window, `acp` runs the agent that edits them (and keeps its data to
/// itself, by `private` in its settings), and two of Moonframe's install things.
pub(super) const CLOSED: [&str; 6] = [
    "acp",
    "herdr",
    "material",
    "sheprd_details",
    "sheprd_layouts",
    "skills",
];

pub(super) fn permissions() -> HostPermissions {
    let permissions = GUARDED.into_iter().fold(
        HostPermissions::new(PERMISSIONS),
        |permissions, provider| permissions.reading(provider, READ),
    );
    let permissions = INHERITED
        .into_iter()
        .fold(permissions, |permissions, provider| {
            permissions.reading(provider, PROJECTS)
        });
    CLOSED
        .into_iter()
        .chain(INHERITED)
        .fold(permissions, |permissions, provider| {
            permissions.sending(provider, |_| Needs::Never)
        })
        .sending("sheprd", needs)
}

/// What a message to `provider:sheprd` takes. One not named here is for
/// Sheprd's own mods: a new action is closed until someone decides.
pub(super) fn needs(message: &Data) -> Needs {
    match action(message) {
        Some(Action::Command(_)) => Needs::Click(COMMANDS),
        Some(Action::Agents(AgentsAction::Hold(_))) => Needs::Permission(NAVIGATE),
        Some(
            Action::Agents(_)
            | Action::DevicesOverview
            | Action::FocusPane { .. }
            | Action::FocusWorkspace { .. }
            | Action::OpenPullRequest { .. }
            | Action::Panel(_)
            | Action::SelectDevice(_)
            | Action::Usage(_),
        ) => Needs::Click(NAVIGATE),
        _ => Needs::Never,
    }
}
