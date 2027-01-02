-- The status bar's agents: a square for each, always in the same place, with
-- one line on whoever just called, then whoever waits longest. A click lists
-- them with their last two hours.
--
-- Sheprd decides what each square and the line say (`app.sheprd_agents`) and
-- plays the sounds; this draws it. What an agent asks is not told here: the
-- line is then `asks`, and the shell puts Sheprd's own question and answers
-- beside the squares.

local SHEPRD = "provider:sheprd"

local WIDTH = 7
local GAP = 2
-- Extra room between two devices.
local HOST_GAP = 6
-- One that needs you stands up, so color is not all that tells it apart.
local HEIGHT = 9
local TALL = 16
local RING = 20
local LINE_MOST = 540
local NAME_MOST = 200
local LIST_WIDTH = 700
local LIST_HEIGHT = 380
local CELL = 8
local CELL_HEIGHT = 12

local function colored(text: string, color: string?, more: any?)
	local props: any = { text, size = "normal", style = { color = color } }
	for key, value in more or {} do props[key] = value end
	return ui.text(props)
end

local function square(one, colors)
	return ui.row {
		height = RING,
		shrink = false,
		align = "center", justify = "center",
		gap = "none",
		tooltip = one.hint,
		style = {
			margin = { left = if one.apart then HOST_GAP else 0 },
			-- The ring of one that just called, in the room around it.
			padding = { x = if one.called then GAP / 2 else GAP / 2 + 1, y = 0 },
			radius = 3,
			border = if one.called then "all" else nil,
			border_color = if one.called then colors[one.phase] else nil,
		},
		ui.row {
			width = WIDTH,
			height = if one.phase == "needs" then TALL - 2 else HEIGHT,
			shrink = false,
			style = { radius = 2, background = colors[one.phase] },
		},
	}
end

-- In a crowded bar the squares fold into how many of each there are.
local function folded(agents): { any }
	local children = {}
	local all = 0
	for _, one in agents.counts do all += one.count end
	for _, one in agents.counts do
		if one.count > 0 and (one.phase ~= "idle" or one.count == all) then
			table.insert(children, ui.row {
				shrink = false, align = "center",
				style = { gap = 4, padding = { x = 4, y = 0 } },
				ui.row { width = 8, height = 8, shrink = false, style = { radius = 4, background = agents.colors[one.phase] } },
				ui.text { tostring(one.count) },
			})
		end
	end
	return children
end

local function strip(agents, theme)
	local children = {}
	if agents.folded then
		children = folded(agents)
	else
		for _, one in agents.squares do
			table.insert(children, square(one, agents.colors))
		end
	end
	return ui.row {
		class = "sheprd-agents-strip",
		shrink = false,
		align = "center",
		gap = "none",
		cursor = "pointer",
		msg = { list = not agents.open },
		accessibility_label = agents.label,
		style = { padding = { x = 4, y = 0 }, radius = 6, background = if agents.open then theme.active else nil },
		table.unpack(children),
	}
end

local function cells(row, shades)
	local children = {}
	for _, shade in row.cells do
		table.insert(children, ui.row {
			width = CELL, height = CELL_HEIGHT, shrink = false,
			style = { radius = 2, background = shades[shade] },
		})
	end
	return ui.row { shrink = false, style = { gap = GAP }, table.unpack(children) }
end

local function list_row(row, list, colors, theme)
	return ui.row {
		class = "sheprd-agents-row",
		shrink = false,
		align = "center",
		cursor = "pointer",
		msg = { open = row.key },
		accessibility_label = `{row.title} · {row.host} · {row.state}`,
		style = { gap = 8, padding = { x = 4, y = 4 }, radius = 6 },
		ui.row { grow = true, ui.text { row.title, truncate = true } },
		ui.row { width = 80, shrink = false, colored(row.host, theme.subtext, { truncate = true }) },
		cells(row, list.shades),
		ui.row { width = 108, shrink = false, colored(row.state, colors[row.phase], { truncate = true }) },
	}
end

local function listing(agents, theme)
	local list = agents.list
	if not list then return ui.row {} end
	local rows = {}
	for _, row in list.rows do
		table.insert(rows, list_row(row, list, agents.colors, theme))
	end
	return ui.column {
		style = {
			gap = 4, padding = { x = 8, y = 8 }, radius = 10,
			background = theme.surface, border = "all", border_color = theme.active,
		},
		ui.row {
			shrink = false, justify = "between", align = "center",
			style = { padding = { x = 4, y = 0 } },
			ui.text { list.title, weight = "semibold" },
			colored(list.span, theme.subtext),
		},
		ui.column { gap = "none", scroll = "y", max_height = LIST_HEIGHT, table.unpack(rows) },
		if list.more then ui.row { shrink = false, style = { padding = { x = 4, y = 0 } }, colored(list.more, theme.subtext) } else false,
		if list.idle then ui.row { shrink = false, style = { padding = { x = 4, y = 0 } }, colored(list.idle, theme.subtext) } else false,
	}
end

local function button(label: string, msg, theme)
	return ui.row {
		class = "sheprd-agents-button",
		shrink = false,
		align = "center",
		cursor = "pointer",
		msg = msg,
		accessibility_label = label,
		style = { padding = { x = 7, y = 0 }, radius = 4, border = "all", border_color = theme.active },
		ui.text { label },
	}
end

local function line(agents, theme): any
	local now = agents.line
	if now.kind == "working" then
		return ui.row { shrink = false, align = "center", colored(now.text, theme.subtext) }
	elseif now.kind ~= "finished" and now.kind ~= "needs" then
		return false
	end
	return ui.row {
		align = "center",
		max_width = math.min(LINE_MOST, agents.room or LINE_MOST),
		-- Under the pointer it keeps its agent, so a click lands on the one read.
		pointer = { held = true },
		hover = true,
		style = { gap = 8 },
		if now.count then colored(now.count, agents.colors.needs, { weight = "semibold" }) else false,
		ui.row {
			class = "sheprd-agents-name",
			shrink = false,
			max_width = NAME_MOST,
			cursor = "pointer",
			msg = { open = now.key },
			colored(now.name, if now.kind == "finished" then agents.colors.finished else nil, { weight = "semibold", truncate = true }),
		},
		ui.row { grow = true, colored(now.text, theme.subtext, { truncate = true }) },
		if now.waited then ui.row { shrink = false, colored(now.waited, agents.colors.needs) } else false,
		button(now.open, { open = now.key }, theme),
		if now.next then button(now.next, { next = now.key }, theme) else false,
	}
end

return mod {
	region = "status",
	-- What it reads and may ask for is its own.
	guarded = true,

	init = function()
		return { held = false }
	end,

	update = function(state, msg)
		if type(msg) ~= "table" then return end
		if msg.list ~= nil then
			return state, { { to = SHEPRD, msg = { agents = "list", on = msg.list } } }
		elseif msg.open then
			state.held = false
			return state, { { to = SHEPRD, msg = { agents = "open", key = msg.open } } }
		elseif msg.next then
			return state, { { to = SHEPRD, msg = { agents = "next", key = msg.next } } }
		elseif msg.held then
			-- The pointer tells each move; only coming and going matter.
			local on = msg.phase ~= "leave"
			if on == state.held then return end
			state.held = on
			return state, { { to = SHEPRD, msg = { agents = "hold", on = on } } }
		end
	end,

	view = function(_, app)
		local agents = app.sheprd_agents
		-- `private` until an installed copy of this was allowed to read.
		if not agents or not agents.shown then return ui.row {} end
		local theme = app.sheprd_theme or {}
		return ui.row {
			align = "center",
			style = { gap = 8 },
			ui.popover {
				class = "sheprd-agents-list",
				open = agents.open == true,
				dismiss = { list = false },
				keys = { escape = { list = false } },
				side = "top",
				align = "start",
				gap = 4,
				width = LIST_WIDTH,
				content = if agents.open then listing(agents, theme) else ui.row {},
				strip(agents, theme),
			},
			line(agents, theme),
		}
	end,
}
