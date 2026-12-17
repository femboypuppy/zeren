local zeren = require("./zeren")("keep-going")

zeren.service():on("continued", function(e)
	local title = e.chat
	local session = zeren.sessions()[e.chat]
	if session and session.title then
		title = session.title
	end
	zeren.toast(`Sent "continue" to {title}.`)
end)
