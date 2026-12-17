local zeren = require("./zeren")("account-pin")

local service = zeren.service()

service:on("pinned", function(e)
	zeren.toast(`A new Claude Code chat is running on {e.to}.`)
end)

service:on("lost", function(e)
	zeren.toast(`A saved account was removed; its chats run on the active account now.`)
end)
