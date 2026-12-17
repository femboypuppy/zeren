local zeren = require("./zeren")("checkout-status")

local WHY: { [string]: string } = {
	offline = "isn't reachable right now",
	not_installed = "doesn't have Checkout status installed",
	not_approved = "hasn't allowed Checkout status yet",
	off = "has Checkout status turned off",
	version_mismatch = "has another version of Checkout status",
	old_engine = "needs a newer Zeren",
}

zeren.menu {
	kind = "session",
	id = "checkout-status",
	label = "Checkout status",
	run = function(row: any)
		local session = zeren.sessions()[row.id]
		if not session or not session.cwd then
			zeren.toast("This chat has no checkout")
			return
		end
		zeren.service(session.device):call("status", { cwd = session.cwd }):after(function(s: any)
			local changes = if s.changes == 1 then "1 change" else `{s.changes} changes`
			zeren.toast(`{s.device}: {s.branch} · {changes}`)
		end, function(err: any)
			local words = WHY[zeren.reason(err)]
			zeren.toast(if words then `That device {words}` else tostring(err))
		end)
	end,
}

zeren.service():on("checked", function(data: any)
	print(`checkout-status: {data.cwd} has {data.changes} changes (asked from {data.asked_from})`)
end)
