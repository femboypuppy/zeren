local zeren = require("./zeren")("account-rotate")

local PROVIDER = "claude-code"
local BELOW = 10

local function least_left(row: any): number
	local least = 100
	for _, w in row.windows or {} do
		least = math.min(least, w.remaining)
	end
	return least
end

local function next_account(): (string?, string?)
	local accounts = zeren.accounts({ provider = PROVIDER }):await()
	local usage = zeren.usage({ provider = PROVIDER }):await()
	local left: { [string]: number } = {}
	for _, row in usage do
		left[row.account] = least_left(row)
	end
	local start = 1
	for i, a in accounts do
		if a.active then
			start = i
		end
	end
	for step = 1, #accounts - 1 do
		local a = accounts[(start - 1 + step) % #accounts + 1]
		if a.switchable and not a.active and (left[a.account] or 100) >= BELOW then
			return a.account, a.email
		end
	end
	return nil, nil
end

zeren.on("usage.threshold", function(e)
	local account, email = next_account()
	if not account then
		zeren.emit("stuck", { remaining = e.remaining, window = e.window })
		return
	end
	local done = zeren.switch_account({ provider = PROVIDER, account = account, when_idle = true }):await()
	zeren.emit("rotating", { status = done.status, to = email or account, window = e.window, remaining = e.remaining })
end, { below = BELOW, provider = PROVIDER })

zeren.on("account.switched", function(e)
	if e.by and e.by.plugin == "account-rotate" then
		zeren.emit("rotated", { to = e.email or e.account })
	end
end, { provider = PROVIDER })
