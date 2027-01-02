# Plugins

A plugin adds to Sheprd's Moonframe window, or takes the place of a part of
it, without changing Sheprd. It is a [Moonframe package][moonframe]: a folder
of sandboxed Luau that describes what to draw. The classic window loads none.

[Mods](mods.md) are Sheprd's older way to do this and keep working. Herdr's
plugins are something else: Herdr runs those, and Sheprd shows what they
report.

## Turning them on and off

Open the list with **Settings > Plugins > Manage Plugins…**, **Tools >
Plugins**, the command palette, or `sheprd run plugins`. The window changes as
soon as a plugin does. **Add from Git…** installs one from a repository, and
asks first, as nobody reviewed it. Sheprd has no list of reviewed plugins yet.

## The ones Sheprd ships

**Agent Squares** draws the [agents in the status
bar](../website/docs/notifications.md#agents-in-the-status-bar). It is on
until you turn it off, and comes with the app, so it changes with it. Its code
is in `crates/sheprd-gpui/moonframe/app/plugins/agent-squares`, and a good
start for your own.

The question beside the squares, with its answers, is Sheprd's own, since an
answer can allow a command. No plugin sees what an agent asks, or answers it.
It shows while Agent Squares is on.

## Making one

```
my-plugin/
  moonframe.toml
  icon.svg                  optional
  mods/my-plugin/main.luau
```

```toml
# moonframe.toml
[plugin]
title       = "Waiting"
description = "How many agents wait for you"
permissions = ["sheprd.read"]
```

```luau
-- mods/my-plugin/main.luau
return mod {
	region = "status",
	guarded = true,
	view = function(_, app)
		local agents = app.sheprd_agents
		if not agents or not agents.shown then return ui.row {} end
		for _, one in agents.counts do
			if one.phase == "needs" then return ui.text { `{one.count} waiting` } end
		end
		return ui.row {}
	end,
}
```

Set `guarded = true` on a mod that asks for a permission, so that no other
plugin can borrow it. Moonframe's guide has the elements, settings, icons and
publishing.

## Places

| `region` | Where |
| --- | --- |
| `status` | The start of the status bar |
| `status-right` | Its end |

Sheprd's own items stay between the two, and move to the bar's **+N** shelf
when there is no room. A mod with the name of one of Sheprd's, such as
`worktrees` or `panel`, takes its place. Keep a status bar item short, and at
most 20 high. A list you open for `agents = "list"` may take 720 by 480 above the
bar's start: a web page there hides while it is open.

Your own copy of `main.luau` has these places only once you add their
`ui.region` lines from Sheprd's. Until then plugins draw nothing there, and the
squares are not shown.

## Permissions

An installed plugin reads nothing of your work and does nothing in Sheprd until
you allow it. It lists what it wants under `permissions`, and Sheprd asks.

| Permission | Allows |
| --- | --- |
| `sheprd.read` | Reading the names, folders, branches and status of workspaces, agents and hosts, and the last lines agents wrote |
| `sheprd.projects` | Reading what Moonframe's own providers tell: files, `git`, `github`, `gitlab`, running `agents`, plan `usage`, `feeds`, and recorded or dictated words |
| `sheprd.navigate` | Showing an agent, workspace, panel or pull request when you click |
| `sheprd.commands` | Running any of Sheprd's commands when you click |

- Without `sheprd.read`, `app.sheprd`, `app.sheprd_agents` and the others are
  `{ private = true }`. `app.sheprd_theme`, `app.sheprd_load`, `app.clock` and `app.system` are open to
  all.
- Only a click sends. A timer or a provider's news cannot run a command or move
  you.
- What changes Sheprd's layout, and what is said to the agent that edits it, is
  closed to every plugin. So are messages to Moonframe's own providers, as some
  fetch addresses or listen.
- Plugins Sheprd ships turned on, and files you wrote in your own layout folder,
  need no permission.

## What it can read

`app.sheprd_agents` is what the status bar says of the agents:

| Field | |
| --- | --- |
| `shown` | `false` when no agent runs or **Settings > Status bar > Agents** is off; the rest is then missing |
| `squares` | One per agent, in a steady order: `key`, `phase` (`needs`, `finished`, `working` or `idle`), `hint`, `called` (it just finished or stopped for you), `apart` (the first of another device) |
| `counts` | `phase` and `count`, those that need you first |
| `colors` | The theme's color for each phase |
| `folded` | The bar is too narrow for squares; `squares` is then empty, and `counts` has them all |
| `label` | All of it in words, for a screen reader |
| `line` | Who to name beside them. `kind` is `quiet`, `working`, `finished`, `needs`, or `asks` while Sheprd shows a question |
| `room` | How wide what you draw beside the squares may be, so the bar keeps its own items |
| `open`, `list` | Whether the list is open, and its first 100 rows with their last two hours. `more` says how many it leaves out |

`app.sheprd` has the workspaces, agents and hosts the sidebar shows; see [the
Moonframe window](moonframe.md).

## What it can ask

Send these to `provider:sheprd`:

| Message | Does | Needs |
| --- | --- | --- |
| `{ command = "new_tab" }` | Runs a command of `sheprd commands` | `sheprd.commands` |
| `{ focus_workspace = id, endpoint = host }` | Shows a workspace | `sheprd.navigate` |
| `{ focus_pane = id, endpoint = host }` | Shows an agent's pane | `sheprd.navigate` |
| `{ agents = "open", key = key }` | Shows the agent of a square | `sheprd.navigate` |
| `{ agents = "next", key = key }` | Names the next agent waiting after this one | `sheprd.navigate` |
| `{ agents = "list", on = true }` | Opens or closes the list | `sheprd.navigate` |
| `{ agents = "hold", on = true }` | Keeps the line on its agent while the pointer is there; needs no click | `sheprd.navigate` |

What comes next is in [the plan](plugins-plan.md).

[moonframe]: https://github.com/moonframehq/moonframe/blob/main/docs/plugins.md
