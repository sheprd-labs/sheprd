return mod {
	init = function(previous)
		return previous or {}
	end,
	update = function() end,
	view = function(_, app)
		-- The demo's strip and a development build's, as tall as Sheprd draws them.
		local height = ((app.sheprd or {}).build or {}).height or 0
		if height == 0 then
			return ui.row { height = 0 }
		end
		return ui.row { height = height, shrink = false, ui.view { name = "sheprd", id = "build", props = { region = "build" } } }
	end,
}
