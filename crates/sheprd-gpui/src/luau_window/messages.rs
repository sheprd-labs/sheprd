//! What mods' messages to `provider:sheprd` ask of the window.

use super::new_worktree;
use crate::embed::{Action, Drag, Menu};
use moonframe::Data;

fn project_group_action(message: &Data) -> Option<Action> {
    let field = |key| message.get(key).and_then(Data::as_str);
    let id = || uuid::Uuid::parse_str(field("id")?).ok();
    match field("project_group")? {
        "create" => Some(Action::CreateProjectGroup(field("name")?.to_owned())),
        "remove" => Some(Action::RemoveProjectGroup(id()?)),
        "fold" => Some(Action::ToggleProjectGroup(id()?)),
        "open" => Some(Action::OpenProjectGroup(id()?)),
        "move" => Some(Action::AssignProjectGroup {
            workspace: field("workspace")?.to_owned(),
            group: if message.get("id").is_some() {
                Some(id()?)
            } else {
                None
            },
        }),
        _ => None,
    }
}

/// What the plugin of the status bar's agents asks: `agents` names it, with
/// the agent's `key`, or whether it is `on`.
fn agents_action(message: &Data) -> Option<Action> {
    use crate::overview::AgentsAction::{Hold, List, Next, Open};
    let key = || Some(message.get("key")?.as_str()?.to_owned());
    let on = || message.get("on")?.as_bool();
    Some(Action::Agents(match message.get("agents")?.as_str()? {
        "hold" => Hold(on()?),
        "list" => List(on()?),
        "next" => Next(key()?),
        "open" => Open(key()?),
        _ => return None,
    }))
}

/// What a mod's message to `provider:sheprd` asks for, if anything. A row
/// on another device names it with `endpoint`; without one the selected
/// device's is meant.
pub(super) fn action(message: &Data) -> Option<Action> {
    let text = |key: &str| message.get(key).and_then(Data::as_str).map(str::to_owned);
    let flag = |key: &str| message.get(key).and_then(Data::as_bool);
    let endpoint = text("endpoint");
    let menu = |kind: &str| match kind {
        "agent" => text("pane").map(|pane| Menu::Agent {
            endpoint: endpoint.clone(),
            pane,
        }),
        "device" => endpoint.clone().map(Menu::Device),
        "workspace" => text("workspace").map(|workspace| Menu::Workspace {
            endpoint: endpoint.clone(),
            workspace,
        }),
        _ => None,
    };
    text("command")
        .map(Action::Command)
        .or_else(|| {
            text("focus_workspace").map(|workspace| Action::FocusWorkspace {
                endpoint: endpoint.clone(),
                workspace,
            })
        })
        .or_else(|| {
            text("focus_pane").map(|pane| Action::FocusPane {
                endpoint: endpoint.clone(),
                pane,
            })
        })
        .or_else(|| text("panel").map(Action::Panel))
        .or_else(|| text("menu").and_then(|kind| menu(&kind)).map(Action::Menu))
        .or_else(|| {
            text("note").map(|workspace| Action::EditNote {
                endpoint: endpoint.clone(),
                workspace,
            })
        })
        .or_else(|| {
            text("toggle_repository").map(|key| Action::ToggleRepository {
                endpoint: endpoint.clone(),
                key,
            })
        })
        .or_else(|| {
            let target = text("target")?;
            text("move_workspace").map(|workspace| Action::MoveWorkspace {
                workspace,
                target,
                after: flag("after").unwrap_or(false),
            })
        })
        .or_else(|| agents_action(message))
        .or_else(|| sidebar_width(message))
        .or_else(|| header_trailing(message))
        .or_else(|| device_line(message))
        .or_else(|| chat_turn(message))
        .or_else(|| flag("device_picker").map(|_| Action::DevicePicker))
        .or_else(|| flag("device_picker_dismiss").map(|_| Action::DevicePickerDismiss))
        .or_else(|| text("device_key").map(Action::DevicePickerKey))
        .or_else(|| flag("devices_overview").map(|_| Action::DevicesOverview))
        .or_else(|| text("toggle_device").map(Action::ToggleDevice))
        .or_else(|| text("select_device").map(Action::SelectDevice))
        .or_else(|| project_group_action(message))
        .or_else(|| flag("fold_all").map(Action::FoldAll))
        .or_else(|| flag("toggle_agent_sort").map(|_| Action::ToggleAgentSort))
        .or_else(|| {
            text("toggle_favorite").map(|pane| Action::ToggleFavorite {
                endpoint: endpoint.clone(),
                pane,
            })
        })
        .or_else(|| flag("toggle_merge_hosts").map(|_| Action::ToggleMergeHosts))
        .or_else(|| {
            text("set_merge_hosts")
                .and_then(|mode| match mode.as_str() {
                    "by_host" => Some(crate::config::MergeHosts::ByHost),
                    "merged" => Some(crate::config::MergeHosts::Merged),
                    "hide_host" => Some(crate::config::MergeHosts::HideHost),
                    _ => None,
                })
                .map(Action::SetMergeHosts)
        })
        .or_else(|| flag("three_pane").map(Action::SetThreePane))
        .or_else(|| {
            text("reveal_workspace").map(|workspace| Action::RevealWorkspace {
                endpoint: endpoint.clone(),
                workspace: Some(workspace),
            })
        })
        .or_else(|| {
            flag("clear_reveal_workspace").map(|_| Action::RevealWorkspace {
                endpoint: None,
                workspace: None,
            })
        })
        .or_else(|| flag("open_build_pr").map(|_| Action::OpenBuildPullRequest))
        .or_else(|| {
            text("open_pull_request").map(|workspace| Action::OpenPullRequest {
                endpoint: endpoint.clone(),
                workspace,
            })
        })
        .or_else(|| flag("new_chat").map(|_| Action::NewChat))
        .or_else(|| main_ci(message))
        .or_else(|| new_worktree::action(message))
        .or_else(|| {
            text("new_worktree_for").map(|workspace| Action::NewWorktreeFor {
                endpoint: endpoint.clone(),
                workspace,
                host: text("host"),
                prompt: text("prompt").unwrap_or_default(),
            })
        })
        .or_else(|| text("usage").map(Action::Usage))
        .or_else(|| flag("usage_refresh").map(|_| Action::UsageRefresh))
}

/// The room the layout switcher needs: `header_trailing = pixels`.
fn header_trailing(message: &Data) -> Option<Action> {
    let width = message.get("header_trailing").and_then(Data::as_f64)?;
    // A long layout name or large text makes a wide switcher, which must
    // still be given its room: cap the width rather than drop it.
    (width.is_finite() && width >= 0.0).then_some(Action::HeaderTrailing(width.min(2000.0) as f32))
}

/// A click in the Details pane's CI block: `open_main_ci = true` opens the
/// branch's runs, and with `check = n` (from 1, as Luau counts) that check.
fn main_ci(message: &Data) -> Option<Action> {
    message.get("open_main_ci").and_then(Data::as_bool)?;
    let check = match message.get("check").and_then(Data::as_f64) {
        Some(n) if n >= 1.0 && n.fract() == 0.0 => Some(n as usize - 1),
        Some(_) => return None,
        None => None,
    };
    Some(Action::OpenMainCi(check))
}

/// A drag of the sidebar's edge: `pointer = { sidebar_width = true }` sends
/// its `phase`, its `dx` since the press, and the press's `clicks`.
fn sidebar_width(message: &Data) -> Option<Action> {
    message.get("sidebar_width").and_then(Data::as_bool)?;
    let dx = message.get("dx").and_then(Data::as_f64).unwrap_or(0.0) as f32;
    let phase = match message.get("phase").and_then(Data::as_str)? {
        "down" => Drag::Down {
            reset: message.get("clicks").and_then(Data::as_f64) == Some(2.0),
        },
        "move" => Drag::Move,
        "up" => Drag::Up,
        _ => return None,
    };
    Some(Action::SidebarWidth { phase, dx })
}

/// A tick of a chat's turns: `chat_turn` names its pane, and the timeline
/// adds the prompt's entry id as `revision`.
fn chat_turn(message: &Data) -> Option<Action> {
    let pane = message.get("chat_turn").and_then(Data::as_str)?.to_owned();
    let entry = message
        .get("revision")
        .and_then(Data::as_str)?
        .parse()
        .ok()?;
    Some(Action::ChatTurn { pane, entry })
}

/// A device picker line's click or hover: `device_line` is its ordinal,
/// `key` its identity, and `how` what was done to it.
fn device_line(message: &Data) -> Option<Action> {
    let ordinal = message.get("device_line").and_then(Data::as_f64)?;
    if ordinal < 0.0 || ordinal.fract() != 0.0 {
        return None;
    }
    let key = message.get("key").and_then(Data::as_str)?.to_owned();
    let action = message
        .get("how")
        .and_then(Data::as_str)
        .and_then(crate::menu::LineAction::named)?;
    Some(Action::DeviceLine {
        ordinal: ordinal as usize,
        key,
        action,
    })
}
