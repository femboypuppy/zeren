local zeren = require("./zeren")("session-status")

local WORDS: { [string]: string } = {
	working = "Working",
	input = "Waiting for you",
	approval = "Needs your approval",
	failed = "Stopped",
	done = "Done",
}

zeren.place {
	at = "#page-title",
	after = function(): Node
		local id = zeren.need("session").id
		return ui.text {
			id = "session-status",
			function(): string
				return WORDS[zeren.context_of("session", id).status or ""] or ""
			end,
			text_size = "$font.size.sm",
			color = "$text.secondary",
			tabular = true,
		}
	end,
}
