local zeren = require("./zeren")("account-pin")

local PROVIDER = "claude-code"

local function fewest(): (string?, string?)
	local accounts = zeren.accounts({ provider = PROVIDER }):await()
	local count: { [string]: number } = {}
	for _, pin in zeren.pins({ provider = PROVIDER }):await() do
		count[pin.account] = (count[pin.account] or 0) + 1
	end
	local best: any = nil
	for _, a in accounts do
		if a.pinnable and not a.signed_out and (best == nil or (count[a.account] or 0) < (count[best.account] or 0)) then
			best = a
		end
	end
	if best == nil then
		return nil, nil
	end
	return best.account, best.email
end

zeren.on("run.preparing", function(e)
	local account, email = fewest()
	if account == nil then
		return nil
	end
	zeren.emit("pinned", { chat = e.chat, to = email or account })
	return { account = account }
end, { provider = PROVIDER })

zeren.on("account.unpinned", function(e)
	if e.reason == "removed" then
		zeren.emit("lost", { account = e.account, chat = e.chat })
	end
end, { provider = PROVIDER })
