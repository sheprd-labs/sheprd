-- An agent another chat's agent runs, as one line under that chat in the
-- Agent View, or the line its reported ones fold under. The phones' managed
-- agent line (`HomeWorkerRows.swift`, `WorkerRow.kt`): change them together.

type Props = {
	title: string,
	-- "working", "background", "starting", "needs_you", "failed",
	-- "reported" or "idle"; nil on an open fold, which has no mark.
	standing: string?,
	-- The status in words: on a fold's right, else in the line's tooltip.
	words: string?,
	-- Whether the line above, or below, is another of the caller's agents.
	above: boolean?,
	below: boolean?,
	-- On a fold, whether its agents show.
	expanded: boolean?,
	selected: boolean?,
	-- Whether another agent's row follows in the section's card.
	divider: boolean?,
	last: boolean?,
	theme: any,
}

-- Pinned, as the mod tells the list each row's height (`WORKER_HEIGHT`).
local HEIGHT = 28
local MARK = 14
local RADIUS = 12

local function mark(standing: string?, theme: any)
	local colors = theme.status or {}
	local done = colors.done or theme.success
	local working = colors.working or theme.warning
	local blocked = colors.blocked or theme.danger
	if standing == "working" then
		return ui.icon { "app-status-orbit", spin = true, size = MARK, style = { color = working } }
	elseif standing == "background" then
		return ui.icon { "app-status-background", size = MARK, style = { color = working } }
	elseif standing == "starting" then
		return ui.icon { "app-status-starting", size = MARK, style = { color = theme.muted } }
	elseif standing == "failed" then
		return ui.icon { "app-status-failed", size = MARK, style = { color = blocked } }
	elseif standing == "needs_you" then
		return ui.icon { "circle-alert", size = MARK, style = { color = blocked } }
	elseif standing == "reported" then
		return ui.icon { "circle-check", size = MARK, style = { color = done } }
	end
	return ui.icon { "circle", size = MARK, style = { color = theme.muted } }
end

-- A piece of the line that joins adjacent marks; it keeps its room unseen.
local function link(shown: boolean?, theme: any)
	return ui.row { width = 1, height = 5, shrink = false, style = { background = if shown then theme.muted else nil, opacity = 0.5 } }
end

local function card_color(theme: any): string?
	if theme.surface ~= theme.sidebar then return theme.surface end
	return theme.background or theme.surface
end

return component {
	title = "Sheprd Worker Row",
	category = "Sheprd",
	icon = "git-branch",
	description = "An agent another chat's agent runs, as one line under that chat: its status mark, joined to the next one's, and its title. Also the line its reported agents fold under.",
	when = "In the Agent View's list, under the caller's row, inside the clickable row.",
	props = {
		["title"] = "what the agent works on, or a fold's count",
		["standing"] = "\"working\", \"background\", \"starting\", \"needs_you\", \"failed\", \"reported\" or \"idle\"; nil for no mark",
		["words"] = "the status in words: shown on a fold, else the tooltip",
		["above"] = "whether a line joins it to the mark above",
		["below"] = "whether a line joins it to the mark below",
		["expanded"] = "on a fold, whether its agents show",
		["selected"] = "whether it is the agent shown",
		["divider"] = "whether a hairline ends it, before another agent's row",
		["last"] = "whether it ends the section's card",
		["theme"] = "`app.sheprd_theme`",
	},
	example = { title = "Conversation branching", standing = "reported", words = "Reported 8h ago", below = true, theme = {} },

	build = function(props: Props)
		local theme = props.theme or {}
		local fold = props.expanded ~= nil
		local corner = if props.last then RADIUS else 0
		local background = card_color(theme)
		if props.selected then
			background = if theme.accent and #theme.accent == 7 then `{theme.accent}14` else theme.active
		end
		return ui.row {
			grow = true,
			class = if props.selected then "mf-stream-selected" else "mf-stream-row",
			tooltip = if fold then nil else props.words,
			style = {
				margin = { x = 8, bottom = if props.last then 6 else 0 },
				padding = { left = 14, right = 8 },
				radius = { 0, 0, corner, corner },
				background = background,
			},
			ui.row {
				grow = true,
				height = HEIGHT,
				align = "center",
				style = { gap = 8, border = if props.divider then "bottom" else nil, border_color = theme.active },
				if props.standing then ui.column {
					class = "mf-worker-mark",
					width = MARK,
					height = HEIGHT,
					shrink = false,
					align = "center",
					justify = "center",
					style = { gap = 2 },
					link(props.above, theme),
					mark(props.standing, theme),
					link(props.below, theme),
				} else false,
				ui.row {
					grow = true,
					shrink = true,
					ui.text {
						props.title,
						size = 13,
						truncate = true,
						weight = if fold then "semibold" elseif props.selected then "medium" else "normal",
					},
				},
				if fold and props.words then ui.text { props.words, size = 12, tone = "muted", truncate = true } else false,
				if fold then ui.icon { if props.expanded then "chevron-up" else "chevron-down", size = 12, tone = "muted" } else false,
			},
		}
	end,
}
