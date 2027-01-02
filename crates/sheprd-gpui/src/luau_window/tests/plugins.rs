//! Plugins in the Moonframe window: what an installed one may read and ask of
//! Sheprd, and the status bar's agents, which Sheprd ships as one.
use super::Data;
use crate::luau_window::{action, permissions};
use crate::{overview::AgentsAction, sidebar::hosted::Action};
use moonframe::moonframe_core::{self, Grants, Node, Roots, TextOf, Workspace};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

const SECRET: &str = "swordfish";

/// A plugin in the status bar that draws what it reads, and sends what it is
/// told to, by a click or not.
const SPY: &str = "return mod {
    region = 'status',
    guarded = true,
    subscribe = { 'provider/*' },
    init = function() return { heard = {} } end,
    update = function(state, msg)
        if msg.topic then state.heard[msg.topic] = msg.value return state end
        return state, { { to = msg.to or 'provider:sheprd', msg = msg.say } }
    end,
    view = function(_, app)
        local seen = {}
        for _, name in { 'sheprd', 'sheprd_agents', 'sheprd_details' } do
            table.insert(seen, tostring((app[name] or {}).said))
        end
        return ui.text(table.concat(seen, ' '))
    end,
}";

fn layout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("moonframe/app")
}

fn installed(allowed: &[&str]) -> (tempfile::TempDir, Workspace) {
    installed_as(SPY, allowed)
}

fn installed_as(code: &str, allowed: &[&str]) -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("spy");
    std::fs::create_dir_all(package.join("mods/spy")).unwrap();
    std::fs::write(package.join("mods/spy/main.luau"), code).unwrap();
    let permissions = Arc::new(permissions::permissions());
    let host = allowed
        .iter()
        .fold(moonframe_core::Granted::NONE, |all, name| {
            all.and(permissions.granted(name))
        });
    let grants = Grants {
        host,
        ..Grants::default()
    };
    let roots = Roots::with_packages(layout(), [package.clone()], None)
        .guarding(permissions)
        .granting(&package, grants);
    let mut workspace = Workspace::open(roots, true);
    for provider in ["sheprd", "sheprd_agents", "sheprd_details"] {
        workspace.set_host(provider, Data::map([("said", SECRET.into())]));
    }
    workspace.take_outbox();
    (dir, workspace)
}

fn say(fields: &[(&'static str, Data)]) -> Data {
    Data::map([("say", Data::map(fields.iter().cloned()))])
}

/// What of `message` leaves the spy; `click` for the user's own.
fn sent(workspace: &mut Workspace, message: Data, click: bool) -> usize {
    if click {
        let action = moonframe_core::Action::Send {
            to: Some("spy".into()),
            msg: message,
        };
        workspace.dispatch_press("spy", &action);
    } else {
        workspace.send("spy", "spy", message);
    }
    workspace.take_outbox().len()
}

#[test]
fn a_plugin_not_allowed_reads_nothing_and_runs_nothing() {
    let (_dir, mut workspace) = installed(&[]);
    assert_eq!(workspace.region("status"), ["spy"]);
    let drawn = workspace.drawn_text(&TextOf::Mod("spy".into())).unwrap();
    assert!(drawn.contains("nil") && !drawn.contains(SECRET), "{drawn}");
    let heard = format!("{:?}", workspace.slot("spy").unwrap().state());
    assert!(!heard.contains(SECRET), "{heard}");
    for message in [
        say(&[("command", "remove_worktree".into())]),
        say(&[("focus_pane", "p0".into())]),
        say(&[("agents", "open".into()), ("key", "a".into())]),
    ] {
        assert_eq!(sent(&mut workspace, message, true), 0);
    }
}

#[test]
fn a_plugin_allowed_to_read_still_runs_nothing() {
    let (_dir, mut workspace) = installed(&["sheprd.read"]);
    let drawn = workspace.drawn_text(&TextOf::Mod("spy".into())).unwrap();
    assert_eq!(drawn.matches(SECRET).count(), 3, "{drawn}");
    let message = say(&[("focus_workspace", "w1".into())]);
    assert_eq!(sent(&mut workspace, message, true), 0);
}

#[test]
fn only_the_users_click_runs_a_command_or_moves_them() {
    let all = ["sheprd.read", "sheprd.navigate", "sheprd.commands"];
    for message in [
        say(&[("command", "new_tab".into())]),
        say(&[("focus_pane", "p0".into())]),
        say(&[("agents", "open".into()), ("key", "a".into())]),
    ] {
        let (_dir, mut workspace) = installed(&all);
        // As a timer or a provider's news would.
        assert_eq!(sent(&mut workspace, message.clone(), false), 0);
        let (_dir, mut workspace) = installed(&all);
        assert_eq!(sent(&mut workspace, message, true), 1);
    }
    // One permission is not the other.
    let (_dir, mut workspace) = installed(&["sheprd.navigate"]);
    let command = say(&[("command", "new_tab".into())]);
    assert_eq!(sent(&mut workspace, command, true), 0);
}

#[test]
fn what_changes_the_layout_is_closed_to_every_plugin() {
    let all = ["sheprd.read", "sheprd.navigate", "sheprd.commands"];
    for message in [
        say(&[("new_chat", true.into())]),
        say(&[("toggle_favorite", "p0".into())]),
        Data::map([
            ("to", "provider:acp".into()),
            ("say", Data::map([("a", 1.into())])),
        ]),
        Data::map([
            ("to", "provider:sheprd_layouts".into()),
            ("say", Data::map([("delete", "mine".into())])),
        ]),
    ] {
        let (_dir, mut workspace) = installed(&all);
        assert_eq!(sent(&mut workspace, message, true), 0);
    }
}

/// `docs/plugins.md` shows a whole plugin, which people and agents copy.
#[test]
fn the_guides_plugin_works() {
    let guide = include_str!("../../../../../docs/plugins.md");
    let code = guide.split("```luau").nth(1).unwrap();
    let code = code.split("```").next().unwrap();
    let count = Data::map([("phase", "needs".into()), ("count", 3.into())]);
    let agents = Data::map([("shown", true.into()), ("counts", Data::List(vec![count]))]);
    let (_dir, mut workspace) = installed_as(code, &["sheprd.read"]);
    workspace.set_host("sheprd_agents", agents.clone());
    let spy = TextOf::Mod("spy".into());
    assert_eq!(workspace.drawn_text(&spy).unwrap(), "3 waiting");
    let wrong = workspace.slot("spy").unwrap().view_diagnostics("spy");
    assert!(wrong.is_empty(), "{wrong:?}");
    // Not allowed to read, it draws nothing and is no error.
    let (_dir, mut workspace) = installed_as(code, &[]);
    workspace.set_host("sheprd_agents", agents);
    assert!(workspace.slot("spy").unwrap().error().is_none());
    assert_eq!(workspace.drawn_text(&spy).unwrap_or_default(), "");
}

/// Whether the provider keeps its data from every plugin.
fn private(provider: &str) -> bool {
    let file = layout().join("providers").join(provider);
    let text = std::fs::read_to_string(file.join("provider.toml")).unwrap();
    let settings: toml::Value = toml::from_str(&text).unwrap();
    settings
        .get("settings")
        .and_then(|settings| settings.get("private"))
        .and_then(toml::Value::as_bool)
        == Some(true)
}

/// What is said to the agent that edits the layout stays with it.
#[test]
fn no_plugin_reads_the_layouts_own_agent() {
    assert!(private("acp"));
}

/// Moonframe's own providers come with every layout: the user's files, git and
/// accounts take a permission of their own, and none takes a plugin's messages.
#[test]
fn what_moonframe_reads_of_the_users_projects_takes_a_permission() {
    let code = SPY.replace(
        "'sheprd', 'sheprd_agents', 'sheprd_details'",
        "'files', 'git'",
    );
    for (allowed, seen) in [(&["sheprd.read"][..], 0), (&["sheprd.projects"][..], 2)] {
        let (_dir, mut workspace) = installed_as(&code, allowed);
        for provider in ["files", "git"] {
            workspace.set_host(provider, Data::map([("said", SECRET.into())]));
        }
        let drawn = workspace.drawn_text(&TextOf::Mod("spy".into())).unwrap();
        assert_eq!(drawn.matches(SECRET).count(), seen, "{allowed:?}: {drawn}");
        for provider in permissions::INHERITED {
            let message = Data::map([
                ("to", format!("provider:{provider}").into()),
                ("say", Data::map([("a", 1.into())])),
            ]);
            assert_eq!(sent(&mut workspace, message, true), 0, "{provider}");
        }
    }
}

/// A provider added later is closed to plugins, or said here to be open.
#[test]
fn every_provider_of_sheprds_is_guarded_or_meant_to_be_open() {
    // `material` tells which icon pack is installed.
    const OPEN: [&str; 3] = ["material", "sheprd_load", "sheprd_theme"];
    let guarded = permissions::GUARDED;
    let folder = std::fs::read_dir(layout().join("providers")).unwrap();
    for entry in folder {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let decided =
            guarded.contains(&name.as_str()) || private(&name) || OPEN.contains(&name.as_str());
        assert!(decided, "{name} is readable by every plugin");
    }
}

#[test]
fn the_plugins_messages_become_their_actions() {
    let message = |what: &str, more: (&'static str, Data)| {
        action(&Data::map([("agents", what.into()), more]))
    };
    let agents = |action| Some(Action::Agents(action));
    assert_eq!(
        message("open", ("key", "a".into())),
        agents(AgentsAction::Open("a".into()))
    );
    assert_eq!(
        message("next", ("key", "a".into())),
        agents(AgentsAction::Next("a".into()))
    );
    assert_eq!(
        message("list", ("on", true.into())),
        agents(AgentsAction::List(true))
    );
    assert_eq!(
        message("hold", ("on", false.into())),
        agents(AgentsAction::Hold(false))
    );
    assert_eq!(message("answer", ("key", "a".into())), None);
}

/// Sheprd's layout with the plugins it turns on, as the app lays them.
fn with_shipped(on: bool) -> Workspace {
    let manifest = std::fs::read_to_string(layout().join("moonframe.toml")).unwrap();
    let manifest: toml::Value = toml::from_str(&manifest).unwrap();
    let list = |key: &str| -> Vec<String> {
        let names = manifest["app"][key].as_array().unwrap();
        names
            .iter()
            .map(|name| name.as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(list("plugins_on"), ["agent-squares"]);
    let folders: Vec<PathBuf> = list("plugins")
        .iter()
        .map(|path| layout().join(path.trim_start_matches("./")))
        .filter(|_| on)
        .collect();
    let mut roots = Roots::with_packages(layout(), folders.clone(), None)
        .guarding(Arc::new(permissions::permissions()));
    for folder in &folders {
        roots = roots.trusting(folder);
    }
    let mut workspace = Workspace::open(roots, true);
    let sizes = Data::map([("status_bar", 24_f64.into()), ("height", 800_f64.into())]);
    workspace.send("shell", "shell", sizes);
    workspace.flush();
    workspace
}

fn agents(line: Data, open: bool) -> Data {
    let square = |key: &str, phase: &str| {
        Data::map([
            ("key", key.into()),
            ("phase", phase.into()),
            ("hint", key.into()),
            ("called", (phase == "needs").into()),
            ("apart", false.into()),
        ])
    };
    let row = Data::map([
        ("key", "b".into()),
        ("phase", "needs".into()),
        ("title", "Fix the rail".into()),
        ("host", "studio".into()),
        ("state", "needs you · 3m".into()),
        ("cells", Data::List(vec![1.into(), 8.into()])),
    ]);
    let list = Data::map([
        ("title", "Agents".into()),
        ("span", "Last 2 hours".into()),
        ("rows", Data::List(vec![row])),
        ("shades", Data::List(vec!["#111111".into(); 8])),
    ]);
    let colors = ["idle", "working", "finished", "needs"].map(|phase| (phase, "#223344".into()));
    let mut fields = vec![
        ("shown", true.into()),
        ("label", "2 agents".into()),
        ("folded", false.into()),
        (
            "squares",
            Data::List(vec![square("a", "working"), square("b", "needs")]),
        ),
        ("counts", Data::List(Vec::new())),
        ("colors", Data::map(colors)),
        ("line", line),
        ("open", open.into()),
    ];
    if open {
        fields.push(("list", list));
    }
    Data::map(fields)
}

fn drawn(workspace: &Workspace) -> String {
    let slot = workspace.slot("agent-squares").unwrap();
    assert!(slot.error().is_none(), "{:?}", slot.error());
    // A wrong key or color draws a mark in its place, and is no error.
    let wrong = slot.view_diagnostics("agent-squares");
    assert!(wrong.is_empty(), "{wrong:?}");
    workspace
        .drawn_text(&TextOf::Mod("agent-squares".into()))
        .unwrap_or_default()
}

/// The widths the shell gives the window's own question, where it places it.
fn questions(workspace: &Workspace) -> Vec<Option<f32>> {
    fn find(node: &Node, found: &mut Vec<Option<f32>>, width: Option<f32>) {
        match node {
            Node::View(view)
                if view.props.get("region").and_then(Data::as_str) == Some("agent_question") =>
            {
                found.push(width);
            }
            Node::Stack(stack) => {
                for child in &stack.children {
                    find(child, found, stack.frame.width);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    find(
        workspace.slot("shell").unwrap().view().unwrap(),
        &mut found,
        None,
    );
    found
}

#[test]
fn sheprd_ships_the_status_bars_agents_turned_on() {
    let mut workspace = with_shipped(true);
    assert_eq!(workspace.region("status"), ["agent-squares"]);
    // Nothing before any agent runs.
    workspace.set_host("sheprd_agents", Data::map([("shown", false.into())]));
    assert_eq!(drawn(&workspace), "");
    let line = Data::map([
        ("kind", "finished".into()),
        ("key", "a".into()),
        ("name", "Tidy docs".into()),
        ("text", "finished: “done”".into()),
        ("open", "Read".into()),
    ]);
    workspace.set_host("sheprd_agents", agents(line, false));
    let text = drawn(&workspace);
    assert!(
        text.contains("Tidy docs") && text.contains("Read"),
        "{text}"
    );
    assert!(!text.contains("Fix the rail"), "{text}");
    workspace.set_host(
        "sheprd_agents",
        agents(Data::map([("kind", "quiet".into())]), true),
    );
    let text = drawn(&workspace);
    for part in ["Agents", "Last 2 hours", "Fix the rail", "needs you · 3m"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

/// An answer can allow a command, so the plugin only leaves room for the
/// question, which the shell places; with the plugin off nobody does.
#[test]
fn the_shell_places_the_question_beside_the_squares() {
    let asks = || {
        agents(
            Data::map([("kind", "asks".into()), ("room", 420_f64.into())]),
            false,
        )
    };
    let mut workspace = with_shipped(true);
    workspace.set_host("sheprd_agents", asks());
    assert_eq!(questions(&workspace), [Some(420.)]);
    workspace.set_host(
        "sheprd_agents",
        agents(Data::map([("kind", "quiet".into())]), false),
    );
    assert_eq!(questions(&workspace), [Some(0.)]);
    let mut workspace = with_shipped(false);
    workspace.set_host("sheprd_agents", asks());
    assert!(questions(&workspace).is_empty());
}

/// Turning a plugin on or off starts the layout over, and Sheprd does not
/// report again what did not change.
#[test]
fn the_shell_keeps_its_sizes_as_a_plugin_goes() {
    let mut workspace = with_shipped(true);
    let sizes = [
        ("left", 276_f64),
        ("activity_bar", 44.),
        ("header", 36.),
        ("height", 960.),
        ("header_right", 240.),
        ("status_bar", 22.),
        ("titlebar", 290.),
    ];
    workspace.send(
        "shell",
        "shell",
        Data::map(sizes.map(|(name, size)| (name, size.into()))),
    );
    workspace.flush();
    let roots = Roots::with_packages(layout(), Vec::<PathBuf>::new(), None)
        .guarding(Arc::new(permissions::permissions()));
    workspace.set_roots(roots);
    assert!(workspace.region("status").is_empty());
    let shell = workspace.slot("shell").unwrap().state().unwrap().unwrap();
    for (name, size) in sizes {
        assert_eq!(shell.get(name).and_then(Data::as_f64), Some(size), "{name}");
    }
}
