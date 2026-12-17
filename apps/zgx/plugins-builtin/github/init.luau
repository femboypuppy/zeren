--!strict

local zeren = require("./zeren")("github")
local Badge = require("./badge")
local CardRow = require("./card_row")
local pulls = require("./pulls")(zeren)
local watch = require("./watch")(zeren, pulls)
local Viewer = require("./viewer")(zeren, pulls)
local Board = require("./board")(zeren, pulls, Viewer)
require("./notices")(zeren, watch)

zeren.place {
	at = ".session-title",
	after = function(): Node
		local id = zeren.need("session").id
		local pr = watch.pr(id)
		local panel = zeren.context("panel")
		return ui.show(function(): boolean
			return pr() ~= nil
		end, Badge {
			words = zeren,
			pr = pr,
			on_open = function()
				local now = pr()
				if now and panel then
					zeren.open({ session = id })
					panel.open_tab {
						kind = "github-pr",
						title = if now.title and now.title ~= "" then now.title else `#{now.number}`,
						icon = "pull-request",
						data = { url = now.url, number = now.number, session = id },
					}
				end
			end,
		})
	end,
}

zeren.place {
	at = ".session-card-end",
	after = function(): Node
		local pr = watch.pr(zeren.need("session").id)
		return ui.show(function(): boolean
			return pr() ~= nil
		end, CardRow(pr))
	end,
}

local GitSlot = require("./git_slot")(zeren, watch)
zeren.place {
	at = "slot:git.branch",
	after = GitSlot.build,
}

require("./git_history")(zeren, pulls)

zeren.place {
	at = "slot:zeren.panel.details",
	after = require("./panel_row")(zeren, watch),
}

zeren.tab("github-pr", function(tab: any): Node
	return Viewer { tab = tab }
end)

zeren.page {
	id = "pulls",
	title = zeren.t("page.pulls"),
	icon = "pull-request",
	build = function(page: any): Node
		return Board { page = page, panel = zeren.context("panel") }
	end,
}
